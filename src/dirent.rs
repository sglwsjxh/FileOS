use std::time::{SystemTime, UNIX_EPOCH};

use crate::disk::Disk;
use crate::error::DiskError;
use crate::fat::{EOF, Fat};

pub const DIRENT_SIZE: usize = 40;
pub const NAME_LEN: usize = 23;
pub const ATTR_DIR: u8 = 0b0000_0001;

pub struct DirEntry {
    pub name: [u8; NAME_LEN],
    pub attr: u8,
    pub first_block: u32,
    pub size: u32,
    pub ctime: u32,
    pub mtime: u32,
}

impl Clone for DirEntry {
    fn clone(&self) -> DirEntry {
        DirEntry {
            name: self.name,
            attr: self.attr,
            first_block: self.first_block,
            size: self.size,
            ctime: self.ctime,
            mtime: self.mtime,
        }
    }
}

impl DirEntry {
    pub fn new_file(name: &str, now: u32) -> DirEntry {
        DirEntry {
            name: enc_name(name),
            attr: 0,
            first_block: 0,
            size: 0,
            ctime: now,
            mtime: now,
        }
    }

    pub fn new_dir(name: &str, now: u32) -> DirEntry {
        let mut e = DirEntry::new_file(name, now);
        e.attr = ATTR_DIR;
        e
    }

    pub fn name_str(&self) -> String {
        let len = self
            .name
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.name.len());
        String::from_utf8_lossy(&self.name[..len]).into_owned()
    }

    pub fn is_dir(&self) -> bool {
        self.attr & ATTR_DIR != 0
    }

    pub fn is_free(&self) -> bool {
        self.name[0] == 0
    }

    pub fn is_hidden(&self) -> bool {
        self.name[0] == b'.'
    }

    pub fn to_bytes(&self) -> [u8; DIRENT_SIZE] {
        let mut buf = [0u8; DIRENT_SIZE];
        buf[..NAME_LEN].copy_from_slice(&self.name);
        buf[23] = self.attr;
        buf[24..28].copy_from_slice(&self.first_block.to_le_bytes());
        buf[28..32].copy_from_slice(&self.size.to_le_bytes());
        buf[32..36].copy_from_slice(&self.ctime.to_le_bytes());
        buf[36..40].copy_from_slice(&self.mtime.to_le_bytes());
        buf
    }

    pub fn from_bytes(buf: &[u8]) -> DirEntry {
        let mut name = [0u8; NAME_LEN];
        name.copy_from_slice(&buf[..NAME_LEN]);
        DirEntry {
            name,
            attr: buf[23],
            first_block: u32::from_le_bytes(buf[24..28].try_into().unwrap()),
            size: u32::from_le_bytes(buf[28..32].try_into().unwrap()),
            ctime: u32::from_le_bytes(buf[32..36].try_into().unwrap()),
            mtime: u32::from_le_bytes(buf[36..40].try_into().unwrap()),
        }
    }
}

pub(crate) fn enc_name(name: &str) -> [u8; NAME_LEN] {
    let bytes = name.as_bytes();
    let mut end = bytes.len();
    if end > NAME_LEN {
        end = NAME_LEN;
        while end > 0 && bytes[end] & 0xC0 == 0x80 {
            end -= 1;
        }
    }
    let mut out = [0u8; NAME_LEN];
    out[..end].copy_from_slice(&bytes[..end]);
    out
}

pub fn now_ts() -> u32 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as u32)
        .unwrap_or(0)
}

pub fn read_dir_chain(
    disk: &mut Disk,
    fat: &Fat,
    fb: u32,
    size: u32,
) -> Result<Vec<DirEntry>, DiskError> {
    if fb == 0 && size == 0 {
        return Ok(Vec::new());
    }
    let mut out = Vec::with_capacity(size as usize / DIRENT_SIZE);
    let mut remain = size;
    let mut cur = if fb == 0 { None } else { Some(fb) };
    let mut buf = vec![0u8; disk.block_size() as usize];
    while let Some(b) = cur {
        disk.read_block(b, &mut buf)?;
        let take = (remain as usize).min(buf.len());
        if take > 0 {
            let (chks, _) = buf[..take].as_chunks::<DIRENT_SIZE>();
            for chk in chks {
                out.push(DirEntry::from_bytes(chk));
            }
        }
        remain -= take as u32;
        cur = if remain == 0 { None } else { fat.next(b) };
    }
    Ok(out)
}

pub fn write_dir_chain(
    disk: &mut Disk,
    fat: &mut Fat,
    fb: u32,
    old_size: u32,
    ents: &[DirEntry],
) -> Result<u32, DiskError> {
    let bytes = ents.len() * DIRENT_SIZE;
    let nsize = bytes as u32;
    let oblk = old_size.div_ceil(disk.block_size());
    let nblk = nsize.div_ceil(disk.block_size());
    let mut first = fb;
    if nblk > oblk {
        let mut tail = if fb == 0 { None } else { Some(fb) };
        while let Some(b) = tail {
            if fat.next(b).is_none() {
                break;
            }
            tail = fat.next(b);
        }
        let ef = fat.alloc_chain(nblk - oblk)?;
        if let Some(t) = tail {
            fat.set(t, ef);
        } else {
            first = ef;
        }
    } else if nblk < oblk {
        let mut prev = None;
        let mut b = if fb == 0 { None } else { Some(fb) };
        for _ in 0..nblk {
            match b {
                Some(x) => {
                    prev = Some(x);
                    b = fat.next(x);
                }
                None => break,
            }
        }
        if let (Some(p), Some(freed)) = (prev, b) {
            fat.set(p, EOF);
            fat.free_chain(freed);
        }
    }
    let mut b = if nsize == 0 { None } else { Some(first) };
    let mut off = 0;
    let mut buf = vec![0u8; disk.block_size() as usize];
    while let Some(x) = b {
        buf.fill(0);
        let n = (bytes - off).min(buf.len());
        for (si, e) in ents[off / DIRENT_SIZE..]
            .iter()
            .take(n / DIRENT_SIZE)
            .enumerate()
        {
            let eb = e.to_bytes();
            buf[si * DIRENT_SIZE..si * DIRENT_SIZE + DIRENT_SIZE].copy_from_slice(&eb);
        }
        disk.write_block(x, &buf)?;
        off += n;
        b = if off >= bytes { None } else { fat.next(x) };
    }
    Ok(if nsize == 0 { 0 } else { first })
}

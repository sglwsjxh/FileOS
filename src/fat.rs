use crate::disk::Disk;
use crate::error::DiskError;
use crate::superblock::SuperBlock;

pub const FREE: u32 = 0;
pub const EOF: u32 = u32::MAX;
pub const RESERVED: u32 = 1;

pub struct Fat {
    ents: Vec<u32>,
    free_cnt: u32,
    hint: u32,
    ds: u32,
    dirty: bool,
}

impl Fat {
    pub fn new_empty(total_blocks: u32, data_start: u32) -> Fat {
        Fat {
            ents: vec![FREE; total_blocks as usize],
            free_cnt: total_blocks - data_start,
            hint: data_start,
            ds: data_start,
            dirty: false,
        }
    }

    pub fn load(disk: &mut Disk, sb: &SuperBlock) -> Result<Fat, DiskError> {
        let mut ents = vec![FREE; sb.total_blocks as usize];
        let mut buf = vec![0u8; disk.block_size() as usize];
        let per = disk.block_size() as usize / 4;
        for (pos, chk) in (sb.fat_start..).zip(ents.chunks_mut(per)) {
            disk.read_block(pos, &mut buf)?;
            for (si, it) in chk.iter_mut().enumerate() {
                *it = u32::from_le_bytes(buf[si * 4..si * 4 + 4].try_into().unwrap());
            }
        }
        let free_cnt = ents[sb.data_start as usize..]
            .iter()
            .filter(|&&v| v == FREE)
            .count() as u32;
        Ok(Fat {
            ents,
            free_cnt,
            hint: sb.data_start,
            ds: sb.data_start,
            dirty: false,
        })
    }

    pub fn alloc_chain(&mut self, n: u32) -> Result<u32, DiskError> {
        if n == 0 {
            return Ok(0);
        }
        if u64::from(n) > u64::from(self.free_cnt) {
            return Err(DiskError::NoSpace);
        }
        let total = self.ents.len() as u32;
        let mut picks = Vec::with_capacity(n as usize);
        let mut i = self.hint;
        for _ in 0..total - self.ds {
            if self.ents[i as usize] == FREE {
                picks.push(i);
                if picks.len() == n as usize {
                    break;
                }
            }
            i += 1;
            if i >= total {
                i = self.ds;
            }
        }
        if picks.len() < n as usize {
            return Err(DiskError::NoSpace);
        }
        for k in 0..n as usize - 1 {
            self.ents[picks[k] as usize] = picks[k + 1];
        }
        self.ents[*picks.last().unwrap() as usize] = EOF;
        self.free_cnt -= n;
        let last = picks[n as usize - 1];
        self.hint = if last + 1 >= total { self.ds } else { last + 1 };
        self.dirty = true;
        Ok(picks[0])
    }

    pub fn free_chain(&mut self, first: u32) -> u32 {
        if first == 0 {
            return 0;
        }
        let mut cur = first;
        let mut cnt = 0;
        loop {
            let next = self.ents[cur as usize];
            self.ents[cur as usize] = FREE;
            cnt += 1;
            if next == EOF || next == RESERVED || next == FREE {
                break;
            }
            cur = next;
        }
        self.free_cnt += cnt;
        if cnt > 0 {
            self.dirty = true;
        }
        cnt
    }

    pub fn next(&self, block: u32) -> Option<u32> {
        let v = self.ents[block as usize];
        if v == EOF || v == RESERVED || v == FREE {
            None
        } else {
            Some(v)
        }
    }

    pub fn free_count(&self) -> u32 {
        self.free_cnt
    }

    pub fn flush(&mut self, disk: &mut Disk, fat_start: u32) -> Result<(), DiskError> {
        if !self.dirty {
            return Ok(());
        }
        let per = disk.block_size() as usize / 4;
        let mut buf = vec![0u8; disk.block_size() as usize];
        for (pos, chk) in (fat_start..).zip(self.ents.chunks(per)) {
            buf.fill(0);
            for (si, it) in chk.iter().enumerate() {
                buf[si * 4..si * 4 + 4].copy_from_slice(&it.to_le_bytes());
            }
            disk.write_block(pos, &buf)?;
        }
        self.dirty = false;
        Ok(())
    }

    pub(crate) fn set(&mut self, block: u32, val: u32) {
        self.ents[block as usize] = val;
        self.dirty = true;
    }
}

use std::path::{Path, PathBuf};

use crate::dirent::{self, DIRENT_SIZE, DirEntry, now_ts};
use crate::disk::Disk;
use crate::error::DiskError;
use crate::fat::Fat;
use crate::superblock::SuperBlock;

pub const OPEN_TABLE_SIZE: usize = 32;
const TOTAL_BLOCKS: u32 = 64 * 1024 * 1024 / 512; // 64MB / 512B
const BLOCK_SIZE: u32 = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenMode {
    ReadOnly,
    WriteOnly,
    ReadWrite,
}

#[derive(Clone, Copy, Debug)]
pub struct DfInfo {
    pub total_blocks: u32,
    pub free_blocks: u32,
    pub used_blocks: u32,
}

struct OpenSlot {
    path: String,
    first_block: u32,
    size: u32,
    cursor: u32,
    mode: OpenMode,
    occupied: bool,
}

impl Default for OpenSlot {
    fn default() -> OpenSlot {
        OpenSlot {
            path: String::new(),
            first_block: 0,
            size: 0,
            cursor: 0,
            mode: OpenMode::ReadWrite,
            occupied: false,
        }
    }
}

pub struct FileOs {
    disk: Disk,
    fat: Fat,
    sb: SuperBlock,
    cwd: String,
    open_table: [OpenSlot; OPEN_TABLE_SIZE],
    pub(crate) image_path: PathBuf,
}

impl FileOs {
    pub fn format(path: &Path) -> Result<FileOs, DiskError> {
        let mut disk = Disk::create(path, TOTAL_BLOCKS, BLOCK_SIZE)?;
        let sb = SuperBlock::new(TOTAL_BLOCKS, BLOCK_SIZE);
        disk.write_block(0, &sb.to_bytes())?;
        // FAT 区与根目录区显式清零
        let zero = vec![0u8; BLOCK_SIZE as usize];
        for b in sb.fat_start..sb.fat_start + sb.fat_blocks {
            disk.write_block(b, &zero)?;
        }
        for b in sb.root_start..sb.root_start + sb.root_blocks {
            disk.write_block(b, &zero)?;
        }
        disk.flush()?;
        let fat = Fat::new_empty(TOTAL_BLOCKS, sb.data_start);
        Ok(FileOs {
            disk,
            fat,
            sb,
            cwd: "/".to_string(),
            open_table: Default::default(),
            image_path: path.to_path_buf(),
        })
    }

    pub fn mount(path: &Path) -> Result<FileOs, DiskError> {
        let mut disk = Disk::open(path)?;
        let mut buf = vec![0u8; BLOCK_SIZE as usize];
        disk.read_block(0, &mut buf)?;
        let sb = SuperBlock::from_bytes(&buf)?;
        let fat = Fat::load(&mut disk, &sb)?;
        Ok(FileOs {
            disk,
            fat,
            sb,
            cwd: "/".to_string(),
            open_table: Default::default(),
            image_path: path.to_path_buf(),
        })
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn mkdir(&mut self, path: &str) -> Result<(), DiskError> {
        let abs = self.normalize(path);
        if abs == "/" {
            return Err(DiskError::AlreadyExists);
        }
        let (parent_abs, name) = split_parent(&abs);
        self.lookup_dir(&parent_abs)?;
        let entry = DirEntry::new_dir(name, now_ts());
        self.mutate_parent(&parent_abs, |entries| {
            if entries.iter().any(|e| !e.is_free() && e.name_str() == name) {
                return Err(DiskError::AlreadyExists);
            }
            match entries.iter_mut().find(|e| e.is_free()) {
                Some(slot) => *slot = entry,
                None => entries.push(entry),
            }
            Ok(())
        })
    }

    pub fn rmdir(&mut self, path: &str) -> Result<(), DiskError> {
        let abs = self.normalize(path);
        if abs == "/" {
            return Err(DiskError::PermissionDenied);
        }
        if self.is_open_path(&abs) {
            return Err(DiskError::PermissionDenied);
        }
        let e = self.lookup_entry(&abs)?.ok_or(DiskError::NotFound)?;
        if !e.is_dir() {
            return Err(DiskError::NotADirectory);
        }
        if self
            .read_dir_contents(&Some(e.clone()))?
            .iter()
            .any(|x| !x.is_free())
        {
            return Err(DiskError::DirectoryNotEmpty);
        }
        if e.first_block != 0 {
            self.fat.free_chain(e.first_block);
        }
        let (parent_abs, name) = split_parent(&abs);
        self.mutate_parent(&parent_abs, |entries| {
            if let Some(slot) = entries
                .iter_mut()
                .find(|x| !x.is_free() && x.name_str() == name)
            {
                slot.name.fill(0);
            }
            Ok(())
        })
    }

    pub fn list(&mut self, path: Option<&str>) -> Result<Vec<DirEntry>, DiskError> {
        let abs = match path {
            Some(p) => self.normalize(p),
            None => self.cwd.clone(),
        };
        let dir = self.lookup_dir(&abs)?;
        Ok(self
            .read_dir_contents(&dir)?
            .into_iter()
            .filter(|e| !e.is_free())
            .collect())
    }

    pub fn cd(&mut self, path: &str) -> Result<(), DiskError> {
        let abs = self.normalize(path);
        self.lookup_dir(&abs)?;
        self.cwd = abs;
        Ok(())
    }

    pub fn create(&mut self, path: &str) -> Result<(), DiskError> {
        let abs = self.normalize(path);
        if abs == "/" {
            return Err(DiskError::AlreadyExists);
        }
        let (parent_abs, name) = split_parent(&abs);
        self.lookup_dir(&parent_abs)?;
        let entry = DirEntry::new_file(name, now_ts());
        self.mutate_parent(&parent_abs, |entries| {
            if entries.iter().any(|e| !e.is_free() && e.name_str() == name) {
                return Err(DiskError::AlreadyExists);
            }
            match entries.iter_mut().find(|e| e.is_free()) {
                Some(slot) => *slot = entry,
                None => entries.push(entry),
            }
            Ok(())
        })
    }

    pub fn delete(&mut self, path: &str) -> Result<(), DiskError> {
        let abs = self.normalize(path);
        if abs == "/" {
            return Err(DiskError::NotFound);
        }
        if self.is_open_path(&abs) {
            return Err(DiskError::PermissionDenied);
        }
        let e = self.lookup_entry(&abs)?.ok_or(DiskError::NotFound)?;
        if e.is_dir() {
            return Err(DiskError::NotADirectory);
        }
        if e.first_block != 0 {
            self.fat.free_chain(e.first_block);
        }
        let (parent_abs, name) = split_parent(&abs);
        self.mutate_parent(&parent_abs, |entries| {
            if let Some(slot) = entries
                .iter_mut()
                .find(|x| !x.is_free() && x.name_str() == name)
            {
                slot.name.fill(0);
            }
            Ok(())
        })
    }

    pub fn open(&mut self, path: &str, mode: OpenMode) -> Result<usize, DiskError> {
        let abs = self.normalize(path);
        let e = self.lookup_entry(&abs)?.ok_or(DiskError::NotFound)?;
        if e.is_dir() {
            return Err(DiskError::NotADirectory);
        }
        let idx = self
            .open_table
            .iter()
            .position(|s| !s.occupied)
            .ok_or(DiskError::TooManyOpenFiles)?;
        self.open_table[idx] = OpenSlot {
            path: abs,
            first_block: e.first_block,
            size: e.size,
            cursor: 0,
            mode,
            occupied: true,
        };
        Ok(idx)
    }

    pub fn close(&mut self, fd: usize) -> Result<(), DiskError> {
        let slot = self.open_table.get_mut(fd).ok_or(DiskError::BadFd)?;
        if !slot.occupied {
            return Err(DiskError::BadFd);
        }
        slot.occupied = false;
        Ok(())
    }

    pub fn read(&mut self, fd: usize, len: u32) -> Result<Vec<u8>, DiskError> {
        let slot = self.open_table.get(fd).ok_or(DiskError::BadFd)?;
        if !slot.occupied {
            return Err(DiskError::BadFd);
        }
        if slot.mode == OpenMode::WriteOnly {
            return Err(DiskError::PermissionDenied);
        }
        let (first, size, cursor) = (slot.first_block, slot.size, slot.cursor);
        let want = len.min(size.saturating_sub(cursor));
        let mut out = Vec::with_capacity(want as usize);
        if want > 0 {
            let bs = self.sb.block_size;
            let mut buf = vec![0u8; bs as usize];
            let mut b = first;
            for _ in 0..cursor / bs {
                match self.fat.next(b) {
                    Some(nb) => b = nb,
                    None => return Ok(Vec::new()),
                }
            }
            let mut off = 0usize;
            let mut blk_off = (cursor % bs) as usize;
            loop {
                self.disk.read_block(b, &mut buf)?;
                let take = (want as usize - off).min(bs as usize - blk_off);
                out.extend_from_slice(&buf[blk_off..blk_off + take]);
                off += take;
                if off >= want as usize {
                    break;
                }
                match self.fat.next(b) {
                    Some(nb) => {
                        b = nb;
                        blk_off = 0;
                    }
                    None => break,
                }
            }
        }
        self.open_table[fd].cursor += want;
        Ok(out)
    }

    pub fn write(&mut self, fd: usize, data: &[u8]) -> Result<u32, DiskError> {
        let slot = self.open_table.get(fd).ok_or(DiskError::BadFd)?;
        if !slot.occupied {
            return Err(DiskError::BadFd);
        }
        if slot.mode == OpenMode::ReadOnly {
            return Err(DiskError::PermissionDenied);
        }
        if data.is_empty() {
            return Ok(0);
        }
        let (path, mut first, size, cursor) =
            (slot.path.clone(), slot.first_block, slot.size, slot.cursor);
        let bs = self.sb.block_size;
        let end = cursor + data.len() as u32;
        let need_blocks = end.div_ceil(bs);
        // 数当前链长并记链尾
        let mut chain_len = 0u32;
        let mut tail = first;
        if first != 0 {
            let mut b = first;
            loop {
                chain_len += 1;
                match self.fat.next(b) {
                    Some(nb) => {
                        tail = nb;
                        b = nb;
                    }
                    None => break,
                }
            }
        }
        if need_blocks > chain_len {
            let extra = self.fat.alloc_chain(need_blocks - chain_len)?;
            if chain_len == 0 {
                first = extra;
            } else {
                self.fat.set(tail, extra);
            }
        }
        // 逐块定位写，新分配块先清零再写片段
        let mut b = first;
        for _ in 0..cursor / bs {
            b = self.fat.next(b).ok_or_else(broken_chain)?;
        }
        let mut buf = vec![0u8; bs as usize];
        let mut blk_idx = cursor / bs;
        let mut blk_off = (cursor % bs) as usize;
        let mut off = 0usize;
        while off < data.len() {
            if blk_idx < chain_len {
                self.disk.read_block(b, &mut buf)?;
            } else {
                buf.fill(0);
            }
            let take = (data.len() - off).min(bs as usize - blk_off);
            buf[blk_off..blk_off + take].copy_from_slice(&data[off..off + take]);
            self.disk.write_block(b, &buf)?;
            off += take;
            blk_off = 0;
            blk_idx += 1;
            if off < data.len() {
                b = self.fat.next(b).ok_or_else(broken_chain)?;
            }
        }
        let new_size = size.max(end);
        let now = now_ts();
        let slot = &mut self.open_table[fd];
        slot.first_block = first;
        slot.size = new_size;
        slot.cursor = end;
        self.update_file_entry(&path, first, new_size, now)?;
        Ok(data.len() as u32)
    }

    pub fn seek(&mut self, fd: usize, pos: u32) -> Result<(), DiskError> {
        let slot = self.open_table.get(fd).ok_or(DiskError::BadFd)?;
        if !slot.occupied {
            return Err(DiskError::BadFd);
        }
        if pos > slot.size {
            return Err(DiskError::BadFd);
        }
        self.open_table[fd].cursor = pos;
        Ok(())
    }

    pub fn df(&mut self) -> Result<DfInfo, DiskError> {
        let total = self.sb.total_blocks;
        let free = self.fat.free_count();
        Ok(DfInfo {
            total_blocks: total,
            free_blocks: free,
            used_blocks: total - free,
        })
    }

    pub fn flush(&mut self) -> Result<(), DiskError> {
        self.fat.flush(&mut self.disk, self.sb.fat_start)?;
        self.disk.flush()?;
        Ok(())
    }

    // 相对路径基于 cwd，逐段处理 . 与 ..
    fn normalize(&self, path: &str) -> String {
        let joined = if path.starts_with('/') {
            path.to_string()
        } else {
            format!("{}/{}", self.cwd, path)
        };
        let mut segs: Vec<&str> = Vec::new();
        for seg in joined.split('/') {
            match seg {
                "" | "." => {}
                ".." => {
                    segs.pop();
                }
                s => segs.push(s),
            }
        }
        if segs.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", segs.join("/"))
        }
    }

    // 查绝对路径的目录项，None 表示根目录
    fn lookup_entry(&mut self, abs: &str) -> Result<Option<DirEntry>, DiskError> {
        if abs == "/" {
            return Ok(None);
        }
        let (parent_abs, name) = split_parent(abs);
        let parent = self.lookup_dir(&parent_abs)?;
        for e in self.read_dir_contents(&parent)? {
            if !e.is_free() && e.name_str() == name {
                return Ok(Some(e));
            }
        }
        Err(DiskError::NotFound)
    }

    fn lookup_dir(&mut self, abs: &str) -> Result<Option<DirEntry>, DiskError> {
        match self.lookup_entry(abs)? {
            None => Ok(None),
            Some(e) if e.is_dir() => Ok(Some(e)),
            Some(_) => Err(DiskError::NotADirectory),
        }
    }

    // 读目录内容；None 为根目录，固定区连续 64 块
    fn read_dir_contents(&mut self, dir: &Option<DirEntry>) -> Result<Vec<DirEntry>, DiskError> {
        match dir {
            None => {
                let bs = self.sb.block_size as usize;
                let mut buf = vec![0u8; bs];
                let mut out = Vec::new();
                for b in self.sb.root_start..self.sb.root_start + self.sb.root_blocks {
                    self.disk.read_block(b, &mut buf)?;
                    let (chunks, _) = buf.as_chunks::<DIRENT_SIZE>();
                    out.extend(chunks.iter().map(|c| DirEntry::from_bytes(c)));
                }
                Ok(out)
            }
            Some(e) => dirent::read_dir_chain(&mut self.disk, &self.fat, e.first_block, e.size),
        }
    }

    // 写目录内容并返回新目录项；根目录返回 None，子目录链可能增长
    fn write_dir_contents(
        &mut self,
        dir: &Option<DirEntry>,
        entries: &[DirEntry],
    ) -> Result<Option<DirEntry>, DiskError> {
        match dir {
            None => {
                let cap =
                    (self.sb.root_blocks as usize) * (self.sb.block_size as usize) / DIRENT_SIZE;
                if entries.len() > cap {
                    return Err(DiskError::NoSpace);
                }
                let bs = self.sb.block_size as usize;
                let mut buf = vec![0u8; bs];
                let mut idx = 0usize;
                for b in self.sb.root_start..self.sb.root_start + self.sb.root_blocks {
                    buf.fill(0);
                    let n = (entries.len() - idx).min(bs / DIRENT_SIZE);
                    for (k, e) in entries[idx..idx + n].iter().enumerate() {
                        let eb = e.to_bytes();
                        buf[k * DIRENT_SIZE..k * DIRENT_SIZE + DIRENT_SIZE].copy_from_slice(&eb);
                    }
                    self.disk.write_block(b, &buf)?;
                    idx += n;
                    if idx >= entries.len() {
                        break;
                    }
                }
                Ok(None)
            }
            Some(e) => {
                let first = dirent::write_dir_chain(
                    &mut self.disk,
                    &mut self.fat,
                    e.first_block,
                    e.size,
                    entries,
                )?;
                let mut ne = e.clone();
                ne.first_block = first;
                ne.size = (entries.len() * DIRENT_SIZE) as u32;
                Ok(Some(ne))
            }
        }
    }

    // 在父目录里改条目数组并写回，父目录链增长时同步更新祖父里的父条目
    fn mutate_parent(
        &mut self,
        parent_abs: &str,
        f: impl FnOnce(&mut Vec<DirEntry>) -> Result<(), DiskError>,
    ) -> Result<(), DiskError> {
        let parent = self.lookup_dir(parent_abs)?;
        let mut entries = self.read_dir_contents(&parent)?;
        f(&mut entries)?;
        let new_parent = self.write_dir_contents(&parent, &entries)?;
        if let Some(p) = new_parent
            && parent_abs != "/"
        {
            let (grand_abs, parent_name) = split_parent(parent_abs);
            let grand = self.lookup_dir(&grand_abs)?;
            let mut gentries = self.read_dir_contents(&grand)?;
            if let Some(slot) = gentries
                .iter_mut()
                .find(|e| !e.is_free() && e.name_str() == parent_name)
            {
                *slot = p;
            }
            let _ = self.write_dir_contents(&grand, &gentries)?;
        }
        Ok(())
    }

    fn update_file_entry(
        &mut self,
        abs: &str,
        first_block: u32,
        size: u32,
        mtime: u32,
    ) -> Result<(), DiskError> {
        let (parent_abs, name) = split_parent(abs);
        let parent = self.lookup_dir(&parent_abs)?;
        let mut entries = self.read_dir_contents(&parent)?;
        if let Some(slot) = entries
            .iter_mut()
            .find(|e| !e.is_free() && e.name_str() == name)
        {
            slot.first_block = first_block;
            slot.size = size;
            slot.mtime = mtime;
        }
        let _ = self.write_dir_contents(&parent, &entries)?;
        Ok(())
    }

    // 目标路径本身或其后代路径有打开项即拒绝删除
    fn is_open_path(&self, abs: &str) -> bool {
        let prefix = format!("{abs}/");
        self.open_table
            .iter()
            .any(|s| s.occupied && (s.path == abs || s.path.starts_with(&prefix)))
    }
}

fn split_parent(abs: &str) -> (String, &str) {
    match abs.rfind('/') {
        Some(0) => ("/".to_string(), &abs[1..]),
        Some(i) => (abs[..i].to_string(), &abs[i + 1..]),
        None => ("/".to_string(), abs),
    }
}

fn broken_chain() -> DiskError {
    DiskError::Io(std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        "file chain broken",
    ))
}

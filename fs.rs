use std::path::{Path, PathBuf};

use crate::dirent::{self, DIRENT_SIZE, DirEntry, enc_name, now_ts};
use crate::disk::Disk;
use crate::error::DiskError;
use crate::fat::Fat;
use crate::superblock::SuperBlock;

pub const TBL_LEN: usize = 32;
const NBLK: u32 = 64 * 1024 * 1024 / 512;
const BSZ: u32 = 512;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum OpenMode {
    ReadOnly,
    WriteOnly,
    ReadWrite,
}

#[derive(Default, Clone, Copy)]
pub struct OFlag {
    pub r: bool,
    pub w: bool,
    pub a: bool,
    pub c: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct DfInfo {
    pub total_blocks: u32,
    pub free_blocks: u32,
    pub used_blocks: u32,
}

struct OpenSlot {
    path: String,
    fb: u32,
    size: u32,
    cur: u32,
    mode: OpenMode,
    occ: bool,
}

impl Default for OpenSlot {
    fn default() -> OpenSlot {
        OpenSlot {
            path: String::new(),
            fb: 0,
            size: 0,
            cur: 0,
            mode: OpenMode::ReadWrite,
            occ: false,
        }
    }
}

pub struct FileOs {
    disk: Disk,
    fat: Fat,
    sb: SuperBlock,
    cwd: String,
    tbl: [OpenSlot; TBL_LEN],
    pub(crate) image_path: PathBuf,
}

impl FileOs {
    pub fn format(path: &Path) -> Result<FileOs, DiskError> {
        let mut disk = Disk::create(path, NBLK, BSZ)?;
        let sb = SuperBlock::new(NBLK, BSZ);
        disk.write_block(0, &sb.to_bytes())?;
        let zero = vec![0u8; BSZ as usize];
        for b in sb.fat_start..sb.fat_start + sb.fat_blocks {
            disk.write_block(b, &zero)?;
        }
        for b in sb.root_start..sb.root_start + sb.root_blocks {
            disk.write_block(b, &zero)?;
        }
        disk.flush()?;
        let fat = Fat::new_empty(NBLK, sb.data_start);
        Ok(FileOs {
            disk,
            fat,
            sb,
            cwd: "/".to_string(),
            tbl: Default::default(),
            image_path: path.to_path_buf(),
        })
    }

    pub fn mount(path: &Path) -> Result<FileOs, DiskError> {
        let mut disk = Disk::open(path)?;
        let mut buf = vec![0u8; BSZ as usize];
        disk.read_block(0, &mut buf)?;
        let sb = SuperBlock::from_bytes(&buf)?;
        let fat = Fat::load(&mut disk, &sb)?;
        Ok(FileOs {
            disk,
            fat,
            sb,
            cwd: "/".to_string(),
            tbl: Default::default(),
            image_path: path.to_path_buf(),
        })
    }

    pub fn cwd(&self) -> &str {
        &self.cwd
    }

    pub fn mkdir(&mut self, path: &str) -> Result<(), DiskError> {
        let abs = self.norm(path);
        if abs == "/" {
            return Err(DiskError::AlreadyExists);
        }
        let (pabs, name) = split_parent(&abs);
        self.lookup_dir(&pabs)?;
        let ent = DirEntry::new_dir(name, now_ts());
        self.mutate(&pabs, |ents| {
            if ents
                .iter()
                .any(|e| !e.is_free() && e.name == enc_name(name))
            {
                return Err(DiskError::AlreadyExists);
            }
            match ents.iter_mut().find(|e| e.is_free()) {
                Some(s) => *s = ent,
                None => ents.push(ent),
            }
            Ok(())
        })
    }

    pub fn list(&mut self, path: Option<&str>) -> Result<Vec<DirEntry>, DiskError> {
        let abs = match path {
            Some(p) => self.norm(p),
            None => self.cwd.clone(),
        };
        let dir = self.lookup_dir(&abs)?;
        Ok(self
            .rd_dir(&dir)?
            .into_iter()
            .filter(|e| !e.is_free())
            .collect())
    }

    pub fn cd(&mut self, path: &str) -> Result<(), DiskError> {
        let abs = self.norm(path);
        self.lookup_dir(&abs)?;
        self.cwd = abs;
        Ok(())
    }

    pub fn create(&mut self, path: &str) -> Result<(), DiskError> {
        let abs = self.norm(path);
        if abs == "/" {
            return Err(DiskError::AlreadyExists);
        }
        let (pabs, name) = split_parent(&abs);
        self.lookup_dir(&pabs)?;
        let ent = DirEntry::new_file(name, now_ts());
        self.mutate(&pabs, |ents| {
            if ents
                .iter()
                .any(|e| !e.is_free() && e.name == enc_name(name))
            {
                return Err(DiskError::AlreadyExists);
            }
            match ents.iter_mut().find(|e| e.is_free()) {
                Some(s) => *s = ent,
                None => ents.push(ent),
            }
            Ok(())
        })
    }

    pub fn rm(&mut self, path: &str, rec: bool) -> Result<(), DiskError> {
        let abs = self.norm(path);
        if abs == "/" {
            return Err(DiskError::NotFound);
        }
        if self.is_open(&abs) {
            return Err(DiskError::PermissionDenied);
        }
        let e = self.lookup(&abs)?.ok_or(DiskError::NotFound)?;
        if e.is_dir() {
            if !rec {
                return Err(DiskError::IsADirectory);
            }
            for c in self.rd_dir(&Some(e.clone()))? {
                if c.is_free() {
                    continue;
                }
                let sub = format!("{abs}/{}", c.name_str());
                self.rm(&sub, true)?;
            }
        }
        let e = self.lookup(&abs)?.ok_or(DiskError::NotFound)?;
        if e.first_block != 0 {
            self.fat.free_chain(e.first_block);
        }
        let (pabs, name) = split_parent(&abs);
        self.mutate(&pabs, |ents| {
            if let Some(s) = ents
                .iter_mut()
                .find(|x| !x.is_free() && x.name == enc_name(name))
            {
                s.name.fill(0);
            }
            Ok(())
        })
    }

    pub fn open(&mut self, path: &str, f: OFlag) -> Result<usize, DiskError> {
        if f.w && f.a {
            return Err(DiskError::InvalidArg);
        }
        let abs = self.norm(path);
        if abs == "/" {
            return Err(DiskError::NotADirectory);
        }
        if self.lookup(&abs).is_err() && f.c {
            self.create(&abs)?;
        }
        let mut e = self.lookup(&abs)?.ok_or(DiskError::NotFound)?;
        if e.is_dir() {
            return Err(DiskError::NotADirectory);
        }
        if f.w && e.first_block != 0 {
            self.fat.free_chain(e.first_block);
            self.upd_ent(&abs, 0, 0, now_ts())?;
            e.first_block = 0;
            e.size = 0;
        }
        let mode = match (f.r, f.w || f.a) {
            (true, true) => OpenMode::ReadWrite,
            (false, true) => OpenMode::WriteOnly,
            _ => OpenMode::ReadOnly,
        };
        let cur = if f.a { e.size } else { 0 };
        let i = self
            .tbl
            .iter()
            .position(|s| !s.occ)
            .ok_or(DiskError::TooManyOpenFiles)?;
        self.tbl[i] = OpenSlot {
            path: abs,
            fb: e.first_block,
            size: e.size,
            cur,
            mode,
            occ: true,
        };
        Ok(i)
    }

    pub fn close(&mut self, fd: usize) -> Result<(), DiskError> {
        let s = self.tbl.get_mut(fd).ok_or(DiskError::BadFd)?;
        if !s.occ {
            return Err(DiskError::BadFd);
        }
        s.occ = false;
        Ok(())
    }

    pub fn read(&mut self, fd: usize, len: u32) -> Result<Vec<u8>, DiskError> {
        let s = self.tbl.get(fd).ok_or(DiskError::BadFd)?;
        if !s.occ {
            return Err(DiskError::BadFd);
        }
        if s.mode == OpenMode::WriteOnly {
            return Err(DiskError::PermissionDenied);
        }
        let (fb, size, cur) = (s.fb, s.size, s.cur);
        let want = len.min(size.saturating_sub(cur));
        let mut out = Vec::with_capacity(want as usize);
        if want > 0 {
            let bs = self.sb.block_size;
            let mut buf = vec![0u8; bs as usize];
            let mut b = fb;
            for _ in 0..cur / bs {
                match self.fat.next(b) {
                    Some(nb) => b = nb,
                    None => return Ok(Vec::new()),
                }
            }
            let mut off = 0usize;
            let mut bo = (cur % bs) as usize;
            loop {
                self.disk.read_block(b, &mut buf)?;
                let take = (want as usize - off).min(bs as usize - bo);
                out.extend_from_slice(&buf[bo..bo + take]);
                off += take;
                if off >= want as usize {
                    break;
                }
                match self.fat.next(b) {
                    Some(nb) => {
                        b = nb;
                        bo = 0;
                    }
                    None => break,
                }
            }
        }
        self.tbl[fd].cur += want;
        Ok(out)
    }

    pub fn write(&mut self, fd: usize, data: &[u8]) -> Result<u32, DiskError> {
        let s = self.tbl.get(fd).ok_or(DiskError::BadFd)?;
        if !s.occ {
            return Err(DiskError::BadFd);
        }
        if s.mode == OpenMode::ReadOnly {
            return Err(DiskError::PermissionDenied);
        }
        if data.is_empty() {
            return Ok(0);
        }
        let (path, mut fb, size, cur) = (s.path.clone(), s.fb, s.size, s.cur);
        let bs = self.sb.block_size;
        let end = cur + data.len() as u32;
        let need = end.div_ceil(bs);
        let mut nchain = 0u32;
        let mut tail = fb;
        if fb != 0 {
            let mut b = fb;
            loop {
                nchain += 1;
                match self.fat.next(b) {
                    Some(nb) => {
                        tail = nb;
                        b = nb;
                    }
                    None => break,
                }
            }
        }
        if need > nchain {
            let extra = self.fat.alloc_chain(need - nchain)?;
            if nchain == 0 {
                fb = extra;
            } else {
                self.fat.set(tail, extra);
            }
        }
        let mut b = fb;
        for _ in 0..cur / bs {
            b = self.fat.next(b).ok_or_else(broken)?;
        }
        let mut buf = vec![0u8; bs as usize];
        let mut bi = cur / bs;
        let mut bo = (cur % bs) as usize;
        let mut off = 0usize;
        while off < data.len() {
            if bi < nchain {
                self.disk.read_block(b, &mut buf)?;
            } else {
                buf.fill(0);
            }
            let take = (data.len() - off).min(bs as usize - bo);
            buf[bo..bo + take].copy_from_slice(&data[off..off + take]);
            self.disk.write_block(b, &buf)?;
            off += take;
            bo = 0;
            bi += 1;
            if off < data.len() {
                b = self.fat.next(b).ok_or_else(broken)?;
            }
        }
        let nsize = size.max(end);
        let now = now_ts();
        let s = &mut self.tbl[fd];
        s.fb = fb;
        s.size = nsize;
        s.cur = end;
        self.upd_ent(&path, fb, nsize, now)?;
        Ok(data.len() as u32)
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

    pub fn is_dir(&mut self, path: &str) -> Result<bool, DiskError> {
        let abs = self.norm(path);
        match self.lookup(&abs)? {
            Some(e) => Ok(e.is_dir()),
            None => Ok(true),
        }
    }

    pub fn rename(&mut self, src: &str, dst: &str) -> Result<(), DiskError> {
        let sabs = self.norm(src);
        let dabs = self.norm(dst);
        if sabs == "/" || dabs == "/" {
            return Err(DiskError::InvalidArg);
        }
        if self.is_open(&sabs) {
            return Err(DiskError::PermissionDenied);
        }
        if dabs.starts_with(&format!("{sabs}/")) {
            return Err(DiskError::InvalidArg);
        }
        let e = self.lookup(&sabs)?.ok_or(DiskError::NotFound)?;
        if self.lookup(&dabs).is_ok() {
            return Err(DiskError::AlreadyExists);
        }
        let (sp, sname) = split_parent(&sabs);
        let (dp, dname) = split_parent(&dabs);
        self.lookup_dir(&dp)?;
        self.mutate(&sp, |ents| {
            if let Some(s) = ents
                .iter_mut()
                .find(|x| !x.is_free() && x.name == enc_name(sname))
            {
                s.name.fill(0);
            }
            Ok(())
        })?;
        let mut ne = e.clone();
        ne.name = enc_name(dname);
        self.mutate(&dp, |ents| {
            if ents
                .iter()
                .any(|x| !x.is_free() && x.name == enc_name(dname))
            {
                return Err(DiskError::AlreadyExists);
            }
            match ents.iter_mut().find(|x| x.is_free()) {
                Some(s) => *s = ne,
                None => ents.push(ne),
            }
            Ok(())
        })
    }

    pub fn flush(&mut self) -> Result<(), DiskError> {
        self.fat.flush(&mut self.disk, self.sb.fat_start)?;
        self.disk.flush()?;
        Ok(())
    }

    fn norm(&self, path: &str) -> String {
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

    fn lookup(&mut self, abs: &str) -> Result<Option<DirEntry>, DiskError> {
        if abs == "/" {
            return Ok(None);
        }
        let (pabs, name) = split_parent(abs);
        let parent = self.lookup_dir(&pabs)?;
        for e in self.rd_dir(&parent)? {
            if !e.is_free() && e.name == enc_name(name) {
                return Ok(Some(e));
            }
        }
        Err(DiskError::NotFound)
    }

    fn lookup_dir(&mut self, abs: &str) -> Result<Option<DirEntry>, DiskError> {
        match self.lookup(abs)? {
            None => Ok(None),
            Some(e) if e.is_dir() => Ok(Some(e)),
            Some(_) => Err(DiskError::NotADirectory),
        }
    }

    fn rd_dir(&mut self, dir: &Option<DirEntry>) -> Result<Vec<DirEntry>, DiskError> {
        match dir {
            None => {
                let bs = self.sb.block_size as usize;
                let mut buf = vec![0u8; bs];
                let mut out = Vec::new();
                for b in self.sb.root_start..self.sb.root_start + self.sb.root_blocks {
                    self.disk.read_block(b, &mut buf)?;
                    let (chks, _) = buf.as_chunks::<DIRENT_SIZE>();
                    out.extend(chks.iter().map(|c| DirEntry::from_bytes(c)));
                }
                Ok(out)
            }
            Some(e) => dirent::read_dir_chain(&mut self.disk, &self.fat, e.first_block, e.size),
        }
    }

    fn wr_dir(
        &mut self,
        dir: &Option<DirEntry>,
        ents: &[DirEntry],
    ) -> Result<Option<DirEntry>, DiskError> {
        match dir {
            None => {
                let cap =
                    (self.sb.root_blocks as usize) * (self.sb.block_size as usize) / DIRENT_SIZE;
                if ents.len() > cap {
                    return Err(DiskError::NoSpace);
                }
                let bs = self.sb.block_size as usize;
                let mut buf = vec![0u8; bs];
                let mut i = 0usize;
                for b in self.sb.root_start..self.sb.root_start + self.sb.root_blocks {
                    buf.fill(0);
                    let n = (ents.len() - i).min(bs / DIRENT_SIZE);
                    for (k, e) in ents[i..i + n].iter().enumerate() {
                        let eb = e.to_bytes();
                        buf[k * DIRENT_SIZE..k * DIRENT_SIZE + DIRENT_SIZE].copy_from_slice(&eb);
                    }
                    self.disk.write_block(b, &buf)?;
                    i += n;
                    if i >= ents.len() {
                        break;
                    }
                }
                Ok(None)
            }
            Some(e) => {
                let fb = dirent::write_dir_chain(
                    &mut self.disk,
                    &mut self.fat,
                    e.first_block,
                    e.size,
                    ents,
                )?;
                let mut ne = e.clone();
                ne.first_block = fb;
                ne.size = (ents.len() * DIRENT_SIZE) as u32;
                Ok(Some(ne))
            }
        }
    }

    fn mutate(
        &mut self,
        pabs: &str,
        f: impl FnOnce(&mut Vec<DirEntry>) -> Result<(), DiskError>,
    ) -> Result<(), DiskError> {
        let parent = self.lookup_dir(pabs)?;
        let mut ents = self.rd_dir(&parent)?;
        f(&mut ents)?;
        let np = self.wr_dir(&parent, &ents)?;
        if let Some(p) = np
            && pabs != "/"
        {
            let (gabs, pname) = split_parent(pabs);
            let grand = self.lookup_dir(&gabs)?;
            let mut gents = self.rd_dir(&grand)?;
            if let Some(s) = gents
                .iter_mut()
                .find(|e| !e.is_free() && e.name == enc_name(pname))
            {
                *s = p;
            }
            let _ = self.wr_dir(&grand, &gents)?;
        }
        Ok(())
    }

    fn upd_ent(&mut self, abs: &str, fb: u32, size: u32, mtime: u32) -> Result<(), DiskError> {
        let (pabs, name) = split_parent(abs);
        let parent = self.lookup_dir(&pabs)?;
        let mut ents = self.rd_dir(&parent)?;
        if let Some(s) = ents
            .iter_mut()
            .find(|e| !e.is_free() && e.name == enc_name(name))
        {
            s.first_block = fb;
            s.size = size;
            s.mtime = mtime;
        }
        let _ = self.wr_dir(&parent, &ents)?;
        Ok(())
    }

    fn is_open(&self, abs: &str) -> bool {
        let prefix = format!("{abs}/");
        self.tbl
            .iter()
            .any(|s| s.occ && (s.path == abs || s.path.starts_with(&prefix)))
    }
}

fn split_parent(abs: &str) -> (String, &str) {
    match abs.rfind('/') {
        Some(0) => ("/".to_string(), &abs[1..]),
        Some(i) => (abs[..i].to_string(), &abs[i + 1..]),
        None => ("/".to_string(), abs),
    }
}

fn broken() -> DiskError {
    DiskError::Io(std::io::Error::new(
        std::io::ErrorKind::UnexpectedEof,
        "file chain broken",
    ))
}

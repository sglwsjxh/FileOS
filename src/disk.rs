use std::fs::{File, OpenOptions};
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

use crate::error::DiskError;

pub struct Disk {
    f: File,
    bs: u32,
    nblk: u32,
}

impl Disk {
    pub fn create(path: &Path, total_blocks: u32, block_size: u32) -> Result<Disk, DiskError> {
        let f = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        let len = u64::from(total_blocks) * u64::from(block_size);
        f.set_len(len)?;
        Ok(Disk {
            f,
            bs: block_size,
            nblk: total_blocks,
        })
    }

    pub fn open(path: &Path) -> Result<Disk, DiskError> {
        let f = OpenOptions::new().read(true).write(true).open(path)?;
        let len = f.metadata()?.len();
        let bs = 512u32;
        if len == 0 || len % u64::from(bs) != 0 {
            return Err(DiskError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "invalid disk image length",
            )));
        }
        Ok(Disk {
            f,
            bs,
            nblk: (len / u64::from(bs)) as u32,
        })
    }

    pub fn read_block(&mut self, block: u32, buf: &mut [u8]) -> Result<(), DiskError> {
        if buf.len() != self.bs as usize {
            return Err(DiskError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "buffer length must equal block size",
            )));
        }
        if block >= self.nblk {
            return Err(DiskError::NotFound);
        }
        self.f
            .seek(SeekFrom::Start(u64::from(block) * u64::from(self.bs)))?;
        self.f.read_exact(buf)?;
        Ok(())
    }

    pub fn write_block(&mut self, block: u32, buf: &[u8]) -> Result<(), DiskError> {
        if buf.len() != self.bs as usize {
            return Err(DiskError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidInput,
                "buffer length must equal block size",
            )));
        }
        if block >= self.nblk {
            return Err(DiskError::NotFound);
        }
        self.f
            .seek(SeekFrom::Start(u64::from(block) * u64::from(self.bs)))?;
        self.f.write_all(buf)?;
        Ok(())
    }

    pub fn block_size(&self) -> u32 {
        self.bs
    }

    pub fn flush(&mut self) -> Result<(), DiskError> {
        self.f.flush()?;
        self.f.sync_all()?;
        Ok(())
    }
}

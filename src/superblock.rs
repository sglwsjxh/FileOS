use crate::error::DiskError;

pub const MAGIC: u32 = 0x46494C45;
pub const ROOT_BLOCKS: u32 = 64;

pub struct SuperBlock {
    pub magic: u32,
    pub block_size: u32,
    pub total_blocks: u32,
    pub fat_start: u32,
    pub fat_blocks: u32,
    pub root_start: u32,
    pub root_blocks: u32,
    pub data_start: u32,
    pub free_count: u32,
}

impl SuperBlock {
    pub fn new(total_blocks: u32, block_size: u32) -> SuperBlock {
        let fat_blocks = (u64::from(total_blocks) * 4).div_ceil(u64::from(block_size)) as u32;
        let root_start = 1 + fat_blocks;
        let data_start = root_start + ROOT_BLOCKS;
        SuperBlock {
            magic: MAGIC,
            block_size,
            total_blocks,
            fat_start: 1,
            fat_blocks,
            root_start,
            root_blocks: ROOT_BLOCKS,
            data_start,
            free_count: total_blocks - data_start,
        }
    }

    pub fn to_bytes(&self) -> [u8; 512] {
        let mut buf = [0u8; 512];
        let vals = [
            self.magic,
            self.block_size,
            self.total_blocks,
            self.fat_start,
            self.fat_blocks,
            self.root_start,
            self.root_blocks,
            self.data_start,
            self.free_count,
        ];
        for (i, v) in vals.iter().enumerate() {
            buf[i * 4..i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        buf
    }

    pub fn from_bytes(buf: &[u8]) -> Result<SuperBlock, DiskError> {
        if buf.len() < 512 {
            return Err(DiskError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "superblock buffer too short",
            )));
        }
        let rd = |i: usize| u32::from_le_bytes(buf[i * 4..i * 4 + 4].try_into().unwrap());
        if rd(0) != MAGIC {
            return Err(DiskError::Io(std::io::Error::new(
                std::io::ErrorKind::InvalidData,
                "bad magic: not a fileos image",
            )));
        }
        Ok(SuperBlock {
            magic: MAGIC,
            block_size: rd(1),
            total_blocks: rd(2),
            fat_start: rd(3),
            fat_blocks: rd(4),
            root_start: rd(5),
            root_blocks: rd(6),
            data_start: rd(7),
            free_count: rd(8),
        })
    }
}

//! The interpreter's memory (04 §11.01.07): blocks of bytes. An address
//! is a block's number, plus one, in its high 32 bits and an offset in
//! its low 32; null is 0, and an address below 2^32 (the alignment a
//! value of no size gets) holds no bytes.

/// Why a memory access failed.
#[derive(Debug)]
pub(super) enum Fault {
    /// A state the checker or lowering should have ruled out.
    Bad(String),
    /// The bytes touched passed what the interpreter holds: the run is
    /// out of memory (04 §11.01.07).
    Full,
}

impl From<String> for Fault {
    fn from(why: String) -> Self {
        Fault::Bad(why)
    }
}

/// A block: the bytes touched so far, zeros past them up to its size.
struct Block {
    bytes: Vec<u8>,
    size: u64,
}

#[derive(Default)]
pub(super) struct Memory {
    blocks: Vec<Option<Block>>,
    /// Numbers of freed blocks, for the next allocation.
    free: Vec<u32>,
    /// The bytes the live blocks hold.
    held: u64,
}

/// The most bytes one block holds: an offset is 32 bits.
pub(super) const BLOCK_LIMIT: u64 = 1 << 32;

/// The most bytes the blocks of a run hold.
const HELD_LIMIT: u64 = 1 << 30;

impl Memory {
    /// A new block of `size` zero bytes; its address.
    pub(super) fn allocate(&mut self, size: u64) -> u64 {
        let bytes = Block {
            bytes: Vec::new(),
            size,
        };
        let index = match self.free.pop() {
            Some(index) => {
                self.blocks[index as usize] = Some(bytes);
                index
            }
            None => {
                self.blocks.push(Some(bytes));
                (self.blocks.len() - 1) as u32
            }
        };
        (u64::from(index) + 1) << 32
    }

    /// Frees the block at `address`, which must be its start.
    pub(super) fn release(&mut self, address: u64) -> Result<(), Fault> {
        let (index, offset) = split(address);
        match self.blocks.get_mut(index) {
            Some(block @ Some(_)) if offset == 0 => {
                if let Some(old) = block.take() {
                    self.held -= old.bytes.len() as u64;
                }
                self.free.push(index as u32);
                Ok(())
            }
            _ => Err(format!("a free of {address:#x}, which starts no block").into()),
        }
    }

    /// Whether `length` more bytes fit in what the interpreter holds.
    pub(super) fn has_room(&self, length: u64) -> bool {
        self.held.saturating_add(length) <= HELD_LIMIT
    }
    /// The bytes of a block from `offset` to `end`, touched.
    fn touch(&mut self, address: u64, length: u64, what: &str) -> Result<&mut [u8], Fault> {
        let (index, offset) = split(address);
        let block = (address >= BLOCK_LIMIT)
            .then(|| self.blocks.get_mut(index).and_then(Option::as_mut))
            .flatten()
            .ok_or_else(|| {
                format!("a {what} of {length} bytes at {address:#x}, which holds none")
            })?;
        let end = offset as u64 + length;
        if end > block.size {
            return Err(
                format!("a {what} of {length} bytes at {address:#x}, past its block").into(),
            );
        }
        let end = end as usize;
        if end > block.bytes.len() {
            let more = (end - block.bytes.len()) as u64;
            if self.held + more > HELD_LIMIT {
                return Err(Fault::Full);
            }
            self.held += more;
            block.bytes.resize(end, 0);
        }
        Ok(&mut block.bytes[offset..end])
    }

    pub(super) fn read(&mut self, address: u64, length: u64) -> Result<&[u8], Fault> {
        if length == 0 {
            return Ok(&[]);
        }
        Ok(self.touch(address, length, "read")?)
    }

    pub(super) fn write(&mut self, address: u64, bytes: &[u8]) -> Result<(), Fault> {
        if bytes.is_empty() {
            return Ok(());
        }
        self.touch(address, bytes.len() as u64, "write")?
            .copy_from_slice(bytes);
        Ok(())
    }

    /// Copies `length` bytes from `from` to `to`; the two may overlap.
    pub(super) fn copy(&mut self, to: u64, from: u64, length: u64) -> Result<(), Fault> {
        let bytes = self.read(from, length)?.to_vec();
        self.write(to, &bytes)
    }

    pub(super) fn word(&mut self, address: u64) -> Result<u64, Fault> {
        Ok(word(self.read(address, 8)?))
    }

    pub(super) fn set_word(&mut self, address: u64, value: u64) -> Result<(), Fault> {
        self.write(address, &value.to_le_bytes())
    }
}

fn split(address: u64) -> (usize, usize) {
    (
        ((address >> 32) as usize).wrapping_sub(1),
        (address & 0xffff_ffff) as usize,
    )
}

/// The little-endian word that starts `bytes`.
pub(super) fn word(bytes: &[u8]) -> u64 {
    let mut word = [0; 8];
    let n = bytes.len().min(8);
    word[..n].copy_from_slice(&bytes[..n]);
    u64::from_le_bytes(word)
}

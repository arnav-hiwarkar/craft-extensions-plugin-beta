use crate::error::Error;
use memmap2::{Mmap, MmapMut};
use serde::{Deserialize, Serialize};
use std::hash::{BuildHasher, RandomState};
use std::sync::atomic::{AtomicU64, Ordering};

pub const MAX_BUFFER_BYTES: usize = 1 << 31;

const MAGIC: [u8; 8] = *b"CRAFTSHM";
const NAME_PREFIX: &str = "/cx";
const NAME_MAX: usize = 31;
const GENERATION: std::ops::Range<usize> = 8..16;
const LENGTH: std::ops::Range<usize> = 16..24;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Format {
    Rgba8,
    Rgba16,
    Rgba16F,
    Rgba32F,
}

impl Format {
    pub fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Rgba8 => 4,
            Self::Rgba16 | Self::Rgba16F => 8,
            Self::Rgba32F => 16,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub stride: u32,
}

impl Layout {
    pub fn packed(format: Format, width: u32, height: u32) -> Result<Layout, Error> {
        let stride = (width as usize).checked_mul(format.bytes_per_pixel()).ok_or(Error::Layout)?;
        Layout::strided(format, width, height, u32::try_from(stride).map_err(|_| Error::Layout)?)
    }

    pub fn strided(format: Format, width: u32, height: u32, stride: u32) -> Result<Layout, Error> {
        let layout = Layout { format, width, height, stride };
        layout.byte_len()?;
        Ok(layout)
    }

    pub fn row_bytes(&self) -> usize {
        self.width as usize * self.format.bytes_per_pixel()
    }

    pub fn byte_len(&self) -> Result<usize, Error> {
        let bpp = self.format.bytes_per_pixel();
        let row = (self.width as usize).checked_mul(bpp).ok_or(Error::Layout)?;
        let stride = self.stride as usize;
        let len = stride.checked_mul(self.height as usize).ok_or(Error::Layout)?;
        let valid = self.width > 0 && self.height > 0 && stride >= row && stride.is_multiple_of(bpp) && len <= MAX_BUFFER_BYTES;
        if valid { Ok(len) } else { Err(Error::Layout) }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Access {
    Read,
    ReadWrite,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lease {
    pub id: u64,
    pub name: String,
    pub generation: u64,
    pub access: Access,
    pub layout: Layout,
}

enum Map {
    Read(Mmap),
    Write(MmapMut),
}

impl Map {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Read(m) => m,
            Self::Write(m) => m,
        }
    }
}

struct Segment {
    name: String,
    owned: bool,
}

impl Drop for Segment {
    fn drop(&mut self) {
        if self.owned {
            os::unlink(&self.name);
        }
    }
}

pub struct Buffer {
    map: Map,
    segment: Segment,
    layout: Layout,
    generation: u64,
    offset: usize,
    len: usize,
}

impl Buffer {
    pub fn create(layout: Layout) -> Result<Buffer, Error> {
        let len = layout.byte_len()?;
        let offset = os::page_size();
        let total = offset + len.next_multiple_of(offset);
        let name = fresh_name();
        let file = os::open(&name, os::Mode::Create)?;
        let segment = Segment { name, owned: true };
        file.set_len(total as u64)?;
        let mut map = os::map_write(&file, total)?;
        map[..MAGIC.len()].copy_from_slice(&MAGIC);
        map[GENERATION].copy_from_slice(&1u64.to_le_bytes());
        map[LENGTH].copy_from_slice(&(len as u64).to_le_bytes());
        Ok(Buffer { map: Map::Write(map), segment, layout, generation: 1, offset, len })
    }

    pub fn open(lease: &Lease) -> Result<Buffer, Error> {
        if !valid_name(&lease.name) {
            return Err(Error::Name);
        }
        let len = lease.layout.byte_len()?;
        let offset = os::page_size();
        let total = offset + len.next_multiple_of(offset);
        let file = os::open(&lease.name, if lease.access == Access::Read { os::Mode::Read } else { os::Mode::Write })?;
        if file.metadata()?.len() < total as u64 {
            return Err(Error::Layout);
        }
        let map = match lease.access {
            Access::Read => Map::Read(os::map_read(&file, total)?),
            Access::ReadWrite => Map::Write(os::map_write(&file, total)?),
        };
        let header = map.bytes();
        if header[..MAGIC.len()] != MAGIC || read_u64(header, LENGTH) != len as u64 {
            return Err(Error::Layout);
        }
        let found = read_u64(header, GENERATION);
        if found != lease.generation {
            return Err(Error::Stale { expected: lease.generation, found });
        }
        let segment = Segment { name: lease.name.clone(), owned: false };
        Ok(Buffer { map, segment, layout: lease.layout, generation: lease.generation, offset, len })
    }

    pub fn lease(&self, id: u64, access: Access) -> Lease {
        Lease { id, name: self.segment.name.clone(), generation: self.generation, access, layout: self.layout }
    }

    pub fn layout(&self) -> Layout {
        self.layout
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn is_current(&self) -> bool {
        read_u64(self.map.bytes(), GENERATION) == self.generation
    }

    pub fn renew(&mut self) -> Result<u64, Error> {
        let Map::Write(map) = &mut self.map else { return Err(Error::NotOwner) };
        if !self.segment.owned {
            return Err(Error::NotOwner);
        }
        self.generation += 1;
        map[GENERATION].copy_from_slice(&self.generation.to_le_bytes());
        Ok(self.generation)
    }

    pub fn pixels(&self) -> &[u8] {
        &self.map.bytes()[self.offset..self.offset + self.len]
    }

    pub fn pixels_mut(&mut self) -> Result<&mut [u8], Error> {
        match &mut self.map {
            Map::Write(map) => Ok(&mut map[self.offset..self.offset + self.len]),
            Map::Read(_) => Err(Error::ReadOnly),
        }
    }

    pub fn row(&self, y: u32) -> Option<&[u8]> {
        let start = (y < self.layout.height).then(|| y as usize * self.layout.stride as usize)?;
        self.pixels().get(start..start + self.layout.row_bytes())
    }

    pub fn row_mut(&mut self, y: u32) -> Result<&mut [u8], Error> {
        let (stride, row) = (self.layout.stride as usize, self.layout.row_bytes());
        let start = if y < self.layout.height { y as usize * stride } else { return Err(Error::Layout) };
        self.pixels_mut()?.get_mut(start..start + row).ok_or(Error::Layout)
    }
}

fn read_u64(bytes: &[u8], at: std::ops::Range<usize>) -> u64 {
    let mut word = [0u8; 8];
    word.copy_from_slice(&bytes[at]);
    u64::from_le_bytes(word)
}

fn fresh_name() -> String {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let nonce = RandomState::new().hash_one(NEXT.fetch_add(1, Ordering::Relaxed));
    format!("{NAME_PREFIX}{:x}.{nonce:x}", std::process::id())
}

fn valid_name(name: &str) -> bool {
    name.len() <= NAME_MAX
        && name.strip_prefix(NAME_PREFIX).is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_hexdigit() || b == b'.'))
}

#[allow(unsafe_code)]
mod os {
    use memmap2::{Mmap, MmapMut, MmapOptions};
    use std::ffi::CString;
    use std::fs::File;
    use std::io;
    use std::os::fd::{FromRawFd, OwnedFd};

    pub enum Mode {
        Create,
        Read,
        Write,
    }

    #[cfg(target_os = "macos")]
    const PERMISSIONS: libc::c_uint = 0o600;
    #[cfg(not(target_os = "macos"))]
    const PERMISSIONS: libc::mode_t = 0o600;

    pub fn open(name: &str, mode: Mode) -> io::Result<File> {
        let name = CString::new(name).map_err(|_| io::Error::from(io::ErrorKind::InvalidInput))?;
        let flags = match mode {
            Mode::Create => libc::O_RDWR | libc::O_CREAT | libc::O_EXCL,
            Mode::Read => libc::O_RDONLY,
            Mode::Write => libc::O_RDWR,
        };
        let fd = unsafe { libc::shm_open(name.as_ptr(), flags, PERMISSIONS) };
        if fd < 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(File::from(unsafe { OwnedFd::from_raw_fd(fd) }))
    }

    pub fn unlink(name: &str) {
        if let Ok(name) = CString::new(name) {
            unsafe { libc::shm_unlink(name.as_ptr()) };
        }
    }

    pub fn map_read(file: &File, len: usize) -> io::Result<Mmap> {
        unsafe { MmapOptions::new().len(len).map(file) }
    }

    pub fn map_write(file: &File, len: usize) -> io::Result<MmapMut> {
        unsafe { MmapOptions::new().len(len).map_mut(file) }
    }

    pub fn page_size() -> usize {
        let size = unsafe { libc::sysconf(libc::_SC_PAGESIZE) };
        usize::try_from(size).ok().filter(|p| p.is_power_of_two() && *p >= 4096).unwrap_or(16384)
    }
}

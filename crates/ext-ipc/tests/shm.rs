use craft_ext_ipc::{Access, Buffer, Error, Format, Layout, MAX_BUFFER_BYTES};

#[test]
fn layouts_carry_stride_and_bytes_per_pixel() {
    let rgba8 = Layout::packed(Format::Rgba8, 3, 2).unwrap();
    assert_eq!((rgba8.stride, rgba8.byte_len().unwrap()), (12, 24));
    assert_eq!(Layout::packed(Format::Rgba16, 3, 2).unwrap().stride, 24);
    assert_eq!(Layout::packed(Format::Rgba16F, 3, 2).unwrap().stride, 24);
    assert_eq!(Layout::packed(Format::Rgba32F, 3, 2).unwrap().byte_len().unwrap(), 96);
    assert_eq!(Layout::strided(Format::Rgba32F, 3, 2, 64).unwrap().byte_len().unwrap(), 128);
    assert!(matches!(Layout::strided(Format::Rgba8, 3, 2, 8), Err(Error::Layout)));
    assert!(matches!(Layout::strided(Format::Rgba8, 3, 2, 14), Err(Error::Layout)));
    assert!(matches!(Layout::packed(Format::Rgba8, 0, 2), Err(Error::Layout)));
    assert!(matches!(Layout::packed(Format::Rgba32F, 65_536, 65_536), Err(Error::Layout)));
    assert_eq!(MAX_BUFFER_BYTES, 2 * 1024 * 1024 * 1024);
}

#[test]
fn pixels_start_page_aligned_and_rows_honour_the_stride() {
    let mut buffer = Buffer::create(Layout::strided(Format::Rgba8, 2, 3, 16).unwrap()).unwrap();
    assert_eq!(buffer.pixels().as_ptr() as usize % 4096, 0);
    assert_eq!(buffer.pixels().len(), 48);
    buffer.row_mut(1).unwrap().copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(&buffer.pixels()[16..24], [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(buffer.row(1).unwrap(), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert_eq!(buffer.row(3), None);
    assert!(matches!(buffer.row_mut(3), Err(Error::Layout)));
}

#[test]
fn a_read_lease_sees_the_pixels_and_cannot_write_or_renew() {
    let mut owner = Buffer::create(Layout::packed(Format::Rgba16, 1, 1).unwrap()).unwrap();
    owner.pixels_mut().unwrap().copy_from_slice(&[1, 2, 3, 4, 5, 6, 7, 8]);
    let mut reader = Buffer::open(&owner.lease(1, Access::Read)).unwrap();
    assert_eq!(reader.pixels(), [1, 2, 3, 4, 5, 6, 7, 8]);
    assert!(matches!(reader.pixels_mut(), Err(Error::ReadOnly)));
    assert!(matches!(reader.renew(), Err(Error::NotOwner)));
    let mut writer = Buffer::open(&owner.lease(2, Access::ReadWrite)).unwrap();
    assert!(matches!(writer.renew(), Err(Error::NotOwner)));
    writer.pixels_mut().unwrap()[0] = 99;
    assert_eq!((owner.pixels()[0], reader.pixels()[0]), (99, 99));
}

#[test]
fn renewing_makes_older_leases_stale() {
    let mut owner = Buffer::create(Layout::packed(Format::Rgba8, 4, 4).unwrap()).unwrap();
    let first = owner.lease(1, Access::Read);
    let reader = Buffer::open(&first).unwrap();
    assert_eq!((first.generation, reader.is_current()), (1, true));
    assert_eq!(owner.renew().unwrap(), 2);
    assert!(!reader.is_current());
    assert!(matches!(Buffer::open(&first), Err(Error::Stale { expected: 1, found: 2 })));
    assert_eq!(Buffer::open(&owner.lease(2, Access::Read)).unwrap().generation(), 2);
}

#[test]
fn a_lease_that_disagrees_with_the_segment_is_refused() {
    let owner = Buffer::create(Layout::packed(Format::Rgba8, 4, 4).unwrap()).unwrap();
    let mut lease = owner.lease(1, Access::Read);
    lease.layout = Layout::packed(Format::Rgba8, 4, 2).unwrap();
    assert!(matches!(Buffer::open(&lease), Err(Error::Layout)));
    lease.layout = Layout::packed(Format::Rgba32F, 64, 64).unwrap();
    assert!(matches!(Buffer::open(&lease), Err(Error::Layout)));
    for name in ["/tmp/x", "/cx", "/cx../etc", "/cxzz", "/cx0123456789abcdef0123456789abc"] {
        lease.name = name.into();
        assert!(matches!(Buffer::open(&lease), Err(Error::Name)), "{name}");
    }
}

#[test]
fn dropping_the_owner_removes_the_segment() {
    let owner = Buffer::create(Layout::packed(Format::Rgba8, 1, 1).unwrap()).unwrap();
    let lease = owner.lease(1, Access::Read);
    drop(owner);
    assert!(matches!(Buffer::open(&lease), Err(Error::Io(e)) if e.kind() == std::io::ErrorKind::NotFound));
}

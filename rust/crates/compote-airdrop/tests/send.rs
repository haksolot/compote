//! Archives made to be sent, read back byte by byte without compote's own reader.

use std::{
    io::{Read, repeat},
    time::{Duration, UNIX_EPOCH},
};

use compote_airdrop::{ArchiveWriter, AskFile, Compression, Error, Limits, Upload};

/// Every header field on its own: magic, device, inode, mode, user, group, links, device,
/// time, name's length, data's length. The time of `.` is when it was made.
const TRIP: &[u8] = b"\
    070707000000000001040755000765000024000002000000???????????00000200000000000.\0\
    0707070000000000020407550007650000240000020000001452477040000000700000000000./Trip\0\
    0707070000000000031006440007650000240000010000001452477040000002000000000005./Trip/note.txt\0hello\
    0707070000000000000000000000000000000000000000000000000000000001300000000000TRAILER!!!\0";

fn trip(compression: Compression) -> Vec<u8> {
    let modified = UNIX_EPOCH + Duration::from_secs(1_700_000_000);
    let mut writer = ArchiveWriter::new(Vec::new(), compression).unwrap();
    writer.directory("./Trip", modified).unwrap();
    writer
        .file("./Trip/note.txt", 5, modified, &b"hello"[..])
        .unwrap();
    writer.finish().unwrap()
}

fn inflate(zlib: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    let mut reader = flate2::bufread::ZlibDecoder::new(zlib);
    reader.read_to_end(&mut out).unwrap();
    assert_eq!(reader.total_in(), zlib.len() as u64);
    out
}

/// The chunks of a DVZip body: whether each is stored, and what it holds.
fn chunks(mut body: &[u8]) -> Vec<(bool, Vec<u8>)> {
    let mut out = Vec::new();
    while !body.is_empty() {
        let (length, rest) = body.split_at(4);
        let length = u32::from_be_bytes(length.try_into().unwrap());
        let (chunk, rest) = rest.split_at((length & 0x7fff_ffff) as usize);
        let stored = length >> 31 == 1;
        out.push((
            stored,
            if stored {
                chunk.to_vec()
            } else {
                inflate(chunk)
            },
        ));
        body = rest;
    }
    out
}

#[track_caller]
fn assert_is_trip(mut archive: Vec<u8>) {
    assert!(archive[48..59].iter().all(|b| (b'0'..=b'7').contains(b)));
    archive[48..59].fill(b'?');
    assert_eq!(
        String::from_utf8_lossy(&archive),
        String::from_utf8_lossy(TRIP)
    );
}

#[test]
fn writes_gzip() {
    let mut archive = Vec::new();
    flate2::read::GzDecoder::new(&trip(Compression::Gzip)[..])
        .read_to_end(&mut archive)
        .unwrap();
    assert_is_trip(archive);
}

#[test]
fn writes_dvzip() {
    let chunks = chunks(&trip(Compression::DvZip));
    assert_eq!(chunks.len(), 1);
    assert!(!chunks[0].0);
    assert_is_trip(chunks[0].1.clone());
}

/// Pieces of 64 KiB, compressed when that makes them smaller.
#[test]
fn stores_what_does_not_compress() {
    let photo: Vec<u8> = (0..150_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let mut noise = Vec::new();
    let mut state = 1u64;
    for _ in 0..40_000 {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1);
        noise.extend((state >> 24).to_le_bytes()[..5].iter());
    }
    let mut writer = ArchiveWriter::new(Vec::new(), Compression::DvZip).unwrap();
    writer
        .file("./noise", 200_000, UNIX_EPOCH, &noise[..])
        .unwrap();
    writer
        .file("./zeros", 200_000, UNIX_EPOCH, repeat(0))
        .unwrap_err();

    let mut writer = ArchiveWriter::new(Vec::new(), Compression::DvZip).unwrap();
    writer
        .file("./noise", 200_000, UNIX_EPOCH, &noise[..])
        .unwrap();
    writer
        .file("./zeros", 200_000, UNIX_EPOCH, repeat(0).take(200_000))
        .unwrap();
    writer
        .file("./photo", 150_000, UNIX_EPOCH, &photo[..])
        .unwrap();
    let body = writer.finish().unwrap();
    let chunks = chunks(&body);
    let (last, whole) = chunks.split_last().unwrap();
    assert!(whole.iter().all(|(_, data)| data.len() == 65536));
    assert!(last.1.len() <= 65536);
    assert!(chunks[1].0, "noise is stored");
    assert!(!chunks[4].0, "zeros are compressed");

    // And compote takes it back.
    let dir = tempfile::tempdir().unwrap();
    let files = ["noise", "zeros", "photo"].map(|name| AskFile {
        name: name.into(),
        file_type: "public.data".into(),
        size: None,
        path: format!("./{name}"),
        is_directory: false,
    });
    let limits = Limits {
        bytes: 550_000,
        entries: 10,
    };
    let mut upload = Upload::new(dir.path(), &files, Compression::DvZip, limits).unwrap();
    assert!(upload.write(&body).unwrap());
    assert_eq!(upload.finish().unwrap().len(), 3);
    assert!(std::fs::read(dir.path().join("noise")).unwrap() == noise);
    assert!(std::fs::read(dir.path().join("photo")).unwrap() == photo);
    assert!(std::fs::read(dir.path().join("zeros")).unwrap() == [0; 200_000]);
}

/// A file that changed since its size was announced would shift all that follows it.
#[test]
fn refuses_a_file_of_another_size() {
    for data in [&b"hell"[..], b"hello!"] {
        let mut writer = ArchiveWriter::new(Vec::new(), Compression::Gzip).unwrap();
        let result = writer.file("./hello.txt", 5, UNIX_EPOCH, data);
        assert!(matches!(result, Err(Error::Archive(_))));
    }
    let mut writer = ArchiveWriter::new(Vec::new(), Compression::Gzip).unwrap();
    let result = writer.file("./huge", 1 << 33, UNIX_EPOCH, repeat(0));
    assert!(matches!(result, Err(Error::TooLarge)));
    let result = writer.file("../x", 0, UNIX_EPOCH, &b""[..]);
    assert!(matches!(result, Err(Error::UnsafeName(_))));
}

#[test]
fn names_the_compression() {
    for (compression, name) in [
        (Compression::Gzip, "application/x-cpio"),
        (Compression::DvZip, "application/x-dvzip"),
    ] {
        assert_eq!(compression.content_type(), name);
        assert_eq!(Compression::from_content_type(name), Some(compression));
    }
    assert_eq!(
        Compression::from_content_type("Application/X-DVZip; a=b"),
        Some(Compression::DvZip)
    );
    assert_eq!(Compression::from_content_type("text/plain"), None);
}

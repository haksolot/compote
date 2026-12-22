//! Uploads unpacked, from archives, gzip and DVZip written by hand.

use std::{fs, path::Path};

use compote_airdrop::{AskFile, Compression, Error, Limits, Upload};

/// `.`, a file and the end, each header field on its own: magic, device, inode, mode, user,
/// group, links, device, time, name's length, data's length.
const HELLO: &[u8] = b"\
    0707070000000000010407550007650000240000020000001452477040000000200000000000.\0\
    0707070000000000021006440007650000240000010000001452477040000001400000000005./hello.txt\0hello\
    0707070000000000000000000000000000000000000000000000000000000001300000000000TRAILER!!!\0";

const FILE: &str = "100644";
const DIR: &str = "040755";

fn entry(name: &str, mode: &str, links: u32, data: &[u8]) -> Vec<u8> {
    let mut out = format!(
        "070707000000000002{mode}000765000024{links:06o}00000014524770400{:06o}{:011o}{name}\0",
        name.len() + 1,
        data.len()
    )
    .into_bytes();
    out.extend(data);
    out
}

/// These entries between `.` and the end.
fn archive(entries: &[(&str, &str, &[u8])]) -> Vec<u8> {
    let mut out = entry(".", DIR, 2, b"");
    for (name, mode, data) in entries {
        out.extend(entry(name, mode, 1, data));
    }
    out.extend(entry("TRAILER!!!", "000000", 0, b""));
    out
}

/// One stored chunk: the length with its top bit set, then the bytes.
fn stored(data: &[u8]) -> Vec<u8> {
    let mut out = (data.len() as u32 | 0x8000_0000).to_be_bytes().to_vec();
    out.extend(data);
    out
}

fn deflated_chunk(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    zlib.write_all(data).unwrap();
    let zlib = zlib.finish().unwrap();
    [&(zlib.len() as u32).to_be_bytes()[..], &zlib].concat()
}

fn gzip(data: &[u8]) -> Vec<u8> {
    use std::io::Write;
    let mut gzip = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    gzip.write_all(data).unwrap();
    gzip.finish().unwrap()
}

fn file(path: &str) -> AskFile {
    AskFile {
        name: path.rsplit('/').next().unwrap().into(),
        file_type: "public.data".into(),
        size: None,
        path: path.into(),
        is_directory: false,
    }
}

fn folder(path: &str) -> AskFile {
    AskFile {
        is_directory: true,
        ..file(path)
    }
}

const LIMITS: Limits = Limits {
    bytes: 1 << 20,
    entries: 100,
};

/// Gives `body` to an upload `step` bytes at a time. The names of what was received.
fn receive_in(
    into: &Path,
    files: &[AskFile],
    compression: Compression,
    body: &[u8],
    step: usize,
) -> Result<Vec<String>, Error> {
    let mut upload = Upload::new(into, files, compression, LIMITS)?;
    for part in body.chunks(step) {
        if upload.write(part)? {
            break;
        }
    }
    Ok(upload
        .finish()?
        .iter()
        .map(|path| {
            assert_eq!(path.parent(), Some(into));
            path.file_name().unwrap().to_str().unwrap().to_owned()
        })
        .collect())
}

fn receive(
    into: &Path,
    files: &[AskFile],
    compression: Compression,
    body: &[u8],
) -> Result<Vec<String>, Error> {
    receive_in(into, files, compression, body, 4096)
}

fn is_empty(dir: &Path) -> bool {
    fs::read_dir(dir).unwrap().next().is_none()
}

/// The upload is refused, and leaves nothing in the directory given nor beside it.
#[track_caller]
fn refused(files: &[AskFile], compression: Compression, body: &[u8]) -> Error {
    let outer = tempfile::tempdir().unwrap();
    let into = outer.path().join("into");
    fs::create_dir(&into).unwrap();
    let error = receive(&into, files, compression, body).expect_err("the upload was accepted");
    assert!(is_empty(&into), "a file was left");
    assert_eq!(fs::read_dir(outer.path()).unwrap().count(), 1);
    error
}

#[test]
fn unpacks_stored_dvzip() {
    let dir = tempfile::tempdir().unwrap();
    let names = receive(
        dir.path(),
        &[file("./hello.txt")],
        Compression::DvZip,
        &stored(HELLO),
    );
    assert_eq!(names.unwrap(), ["hello.txt"]);
    assert_eq!(fs::read(dir.path().join("hello.txt")).unwrap(), b"hello");
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}

/// "hello" deflated without being compressed, by hand: zlib's 2 bytes, a last block of 5
/// bytes and its complement, the data, Adler-32. Chunks of both kinds follow one another.
#[test]
fn unpacks_dvzip_with_both_kinds_of_chunks() {
    let at = HELLO.windows(5).rposition(|w| w == b"hello").unwrap();
    let hello = b"\0\0\0\x10\x78\x01\x01\x05\x00\xfa\xffhello\x06\x2c\x02\x15";
    let body = [
        deflated_chunk(&HELLO[..at]),
        hello.to_vec(),
        stored(&HELLO[at + 5..]),
    ]
    .concat();
    for step in [1, 2, 3, 7, 4096] {
        let dir = tempfile::tempdir().unwrap();
        let files = [file("./hello.txt")];
        receive_in(dir.path(), &files, Compression::DvZip, &body, step).unwrap();
        assert_eq!(fs::read(dir.path().join("hello.txt")).unwrap(), b"hello");
    }
}

/// A gzip member by hand: a header with every optional field, one stored block, and its sums.
#[test]
fn unpacks_gzip() {
    let len = HELLO.len() as u16;
    let body = [
        b"\x1f\x8b\x08\x1e\0\0\0\0\x00\x03\x02\x00xxname\0comment\0\xab\xcd\x01",
        &len.to_le_bytes()[..],
        &(!len).to_le_bytes(),
        HELLO,
        &HELLO_CRC.to_le_bytes(),
        &u32::from(len).to_le_bytes(),
    ]
    .concat();
    for step in [1, 5, 4096] {
        let dir = tempfile::tempdir().unwrap();
        let files = [file("./hello.txt")];
        receive_in(dir.path(), &files, Compression::Gzip, &body, step).unwrap();
        assert_eq!(fs::read(dir.path().join("hello.txt")).unwrap(), b"hello");
    }
    let mut wrong = body.clone();
    let crc = wrong.len() - 8;
    wrong[crc] ^= 1;
    refused(&[file("./hello.txt")], Compression::Gzip, &wrong);
    for end in [0, 1, 9, 30, crc - 3, crc, body.len() - 1] {
        refused(&[file("./hello.txt")], Compression::Gzip, &body[..end]);
    }
}

/// Of HELLO, from Python's zlib.crc32.
const HELLO_CRC: u32 = 0x05cbaa41;

#[test]
fn unpacks_a_file_larger_than_every_buffer() {
    let photo: Vec<u8> = (0..300_000u32)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 13) as u8)
        .collect();
    let whole = archive(&[("./photo.jpg", FILE, &photo)]);
    let chunks: Vec<u8> = whole.chunks(65536).flat_map(stored).collect();
    for (compression, body) in [
        (Compression::DvZip, chunks),
        (Compression::Gzip, gzip(&whole)),
    ] {
        let dir = tempfile::tempdir().unwrap();
        receive_in(dir.path(), &[file("./photo.jpg")], compression, &body, 1378).unwrap();
        assert!(fs::read(dir.path().join("photo.jpg")).unwrap() == photo);
    }
}

#[test]
fn unpacks_folders_and_wrapped_files() {
    let dir = tempfile::tempdir().unwrap();
    let body = stored(&archive(&[
        ("./Trip", DIR, b""),
        ("./Trip/notes.txt", FILE, b"notes"),
        ("./Trip/a/b/deep.txt", FILE, b"deep"),
        ("./Trip/a", DIR, b""),
        ("./Trip/._notes.txt", FILE, b"metadata"),
        ("./one", DIR, b""),
        ("./one/photo.jpg", FILE, b"1"),
        ("./two/photo.jpg", FILE, b"2"),
        ("./two/._photo.jpg", FILE, b"metadata"),
    ]));
    let files = [
        folder("./Trip"),
        file("./one/photo.jpg"),
        file("./two/photo.jpg"),
        // A sender can list a file it does not send, such as a link offered as a .webloc.
        file("./link.webloc"),
    ];
    let names = receive(dir.path(), &files, Compression::DvZip, &body).unwrap();
    assert_eq!(names, ["Trip", "photo.jpg", "photo (1).jpg"]);
    let read = |path: &str| fs::read_to_string(dir.path().join(path)).unwrap();
    assert_eq!(read("Trip/notes.txt"), "notes");
    assert_eq!(read("Trip/a/b/deep.txt"), "deep");
    assert_eq!(read("photo.jpg"), "1");
    assert_eq!(read("photo (1).jpg"), "2");
    assert!(!dir.path().join("Trip/._notes.txt").exists());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);
}

#[test]
fn never_replaces_what_is_there() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("hello.txt"), "mine").unwrap();
    fs::create_dir(dir.path().join("Trip")).unwrap();
    fs::create_dir(dir.path().join("notes")).unwrap();
    let body = stored(&archive(&[
        ("./hello.txt", FILE, b"theirs"),
        ("./Trip", DIR, b""),
        ("./.profile", FILE, b"x"),
        ("./notes", FILE, b"a file where a folder is"),
    ]));
    let files = [
        file("./hello.txt"),
        folder("./Trip"),
        file("./.profile"),
        file("./notes"),
    ];
    assert_eq!(
        receive(dir.path(), &files, Compression::DvZip, &body).unwrap(),
        ["hello (1).txt", "Trip (1)", ".profile", "notes (1)"]
    );
    let mine = fs::read_to_string(dir.path().join("hello.txt")).unwrap();
    assert_eq!(mine, "mine");
}

/// A good file comes first each time: it must go too.
#[test]
fn refuses_unsafe_paths() {
    for path in [
        "../evil",
        "./../evil",
        "./Trip/../../evil",
        "/evil",
        "//evil",
        "./Trip//evil",
        "",
        "./Trip/..",
        "..\\evil",
        "./Trip/\x07",
        "C:\\evil",
    ] {
        let body = stored(&archive(&[
            ("./ok.txt", FILE, b"ok"),
            (path, FILE, b"evil"),
        ]));
        let error = refused(
            &[file("./ok.txt"), folder("./Trip")],
            Compression::DvZip,
            &body,
        );
        assert!(matches!(error, Error::UnsafeName(_)), "{path:?}: {error}");
        // The same path in the list does not make it good.
        let error = refused(&[file(path)], Compression::DvZip, &body);
        assert!(matches!(error, Error::UnsafeName(_)), "{path:?}: {error}");
    }
}

#[test]
fn refuses_links_and_devices() {
    // Symbolic link, character device, block device, FIFO, socket, no type.
    for mode in ["120777", "020644", "060644", "010644", "140644", "000644"] {
        let body = stored(&archive(&[("./hello.txt", mode, b"/etc/passwd")]));
        let error = refused(&[file("./hello.txt")], Compression::DvZip, &body);
        assert!(matches!(error, Error::NotAFile(_)), "{mode}: {error}");
    }
    let hard_link = [
        entry("./hello.txt", FILE, 2, b"x"),
        entry("TRAILER!!!", "000000", 0, b""),
    ]
    .concat();
    let error = refused(
        &[file("./hello.txt")],
        Compression::DvZip,
        &stored(&hard_link),
    );
    assert!(matches!(error, Error::NotAFile(_)));
}

#[test]
fn refuses_what_was_not_listed() {
    let files = [file("./ok.txt"), folder("./Trip"), file("./one/photo.jpg")];
    for (path, mode) in [
        ("./evil.exe", FILE),
        ("./._evil.exe", FILE),
        ("./photo.jpg", FILE),
        ("./one/evil.jpg", FILE),
        ("./other", DIR),
        ("./ok.txt", DIR),
        ("./Trip", FILE),
        ("./Tripwire", FILE),
        ("./ok.txt/x", FILE),
    ] {
        let body = stored(&archive(&[(path, mode, b"")]));
        let error = refused(&files, Compression::DvZip, &body);
        assert!(matches!(error, Error::NotListed(_)), "{path:?}: {error}");
    }
    let twice = archive(&[("./ok.txt", FILE, b"1"), ("ok.txt", FILE, b"2")]);
    let error = refused(&files, Compression::DvZip, &stored(&twice));
    assert!(matches!(error, Error::Duplicate(_)));
    for files in [
        [file("./a"), file("./a/b")],
        [folder("./a"), file("./a/b")],
        [file("./a"), file("./a")],
    ] {
        let error = refused(&files, Compression::DvZip, &stored(&archive(&[])));
        assert!(matches!(error, Error::Duplicate(_)));
    }
}

#[test]
fn refuses_too_much() {
    // 8 MiB of zeros in some tens of kilobytes, in a file that says so...
    let zeros = vec![0; 8 << 20];
    let honest = archive(&[("./big", FILE, &zeros)]);
    // ... after the end of the archive, ...
    let after = [archive(&[]), zeros].concat();
    for whole in [honest, after] {
        for (compression, body) in [
            (Compression::Gzip, gzip(&whole)),
            (Compression::DvZip, deflated_chunk(&whole)),
        ] {
            assert!(body.len() < 100_000);
            let error = refused(&[file("./big")], compression, &body);
            assert!(matches!(error, Error::TooLarge), "{error}");
        }
    }
    // ... in files that are each within the limit, or too many of them.
    let half = vec![0; 600_000];
    let halves = archive(&[("./d/1", FILE, &half), ("./d/2", FILE, &half)]);
    let error = refused(&[folder("./d")], Compression::Gzip, &gzip(&halves));
    assert!(matches!(error, Error::TooLarge));
    let names: Vec<String> = (0..200).map(|i| format!("./d/{i}")).collect();
    let many: Vec<_> = names.iter().map(|n| (n.as_str(), FILE, &b""[..])).collect();
    let error = refused(&[folder("./d")], Compression::Gzip, &gzip(&archive(&many)));
    assert!(matches!(error, Error::TooLarge));
}

/// One entry can make hundreds of folders: they count as entries do.
#[test]
fn counts_the_folders_made_for_what_is_in_them() {
    let within = |entries: u32, archive: &[u8]| {
        let dir = tempfile::tempdir().unwrap();
        let limits = Limits { entries, ..LIMITS };
        let files = [folder("./Trip")];
        let mut upload = Upload::new(dir.path(), &files, Compression::DvZip, limits).unwrap();
        let result = upload.write(&stored(archive));
        if result.is_err() {
            assert!(is_empty(dir.path()), "a folder was left");
        }
        result
    };
    // 1024 bytes, the longest path taken: 507 folders in Trip and a file.
    let deep = format!("./Trip/{}xxx", "a/".repeat(507));
    assert_eq!(deep.len(), 1024);
    let deep = archive(&[(&deep, FILE, b"")]);
    assert!(matches!(within(100, &deep), Err(Error::TooLarge)));

    // ".", Trip, a, b and the file are 5, whether the folders have entries of their own or
    // not, and wherever these come.
    let before: &[(&str, &str, &[u8])] = &[
        ("./Trip", DIR, b""),
        ("./Trip/a", DIR, b""),
        ("./Trip/a/b", DIR, b""),
        ("./Trip/a/b/x", FILE, b""),
    ];
    let after: Vec<_> = before.iter().rev().copied().collect();
    for entries in [before, &after, &before[3..]] {
        let archive = archive(entries);
        assert!(within(5, &archive).unwrap());
        assert!(matches!(within(4, &archive), Err(Error::TooLarge)));
    }
}

#[test]
fn refuses_truncated_and_malformed_chunks() {
    let files = [file("./hello.txt")];
    let whole = stored(HELLO);
    let zlib = deflated_chunk(HELLO);
    for body in [&whole, &zlib] {
        for end in 0..body.len() {
            refused(&files, Compression::DvZip, &body[..end]);
        }
    }
    // A chunk longer or shorter than its zlib stream, an empty one, one that is not zlib, one
    // whose sum is wrong, one that says 2 GiB.
    let mut longer = zlib.clone();
    longer[3] += 1;
    longer.push(0);
    let mut shorter = zlib.clone();
    shorter[3] -= 1;
    let mut sum = zlib.clone();
    *sum.last_mut().unwrap() ^= 1;
    let huge = [&b"\xff\xff\xff\xff"[..], HELLO].concat();
    for body in [
        longer,
        shorter,
        sum,
        huge,
        b"\0\0\0\0".to_vec(),
        b"\x80\0\0\0".to_vec(),
        [&b"\0\0\0\x05hello"[..], &whole].concat(),
    ] {
        let error = refused(&files, Compression::DvZip, &body);
        assert!(matches!(error, Error::Compressed(_)), "{error}");
    }
}

#[test]
fn refuses_malformed_archives() {
    let files = [file("./hello.txt")];
    // Cut in its header, its name, its data, before its end.
    for end in [3, 76, 100, 160, 168, 170, HELLO.len() - 1] {
        let error = refused(&files, Compression::DvZip, &stored(&HELLO[..end]));
        assert!(matches!(error, Error::Incomplete), "{end}: {error}");
    }
    let change = |at: usize, bytes: &[u8]| {
        let mut bad = HELLO.to_vec();
        bad[at..at + bytes.len()].copy_from_slice(bytes);
        stored(&bad)
    };
    for body in [
        change(0, b"070701"),       // another format
        change(20, b"8"),           // not octal
        change(20, b"+"),           // not a digit
        change(59, b"000000"),      // no name
        change(59, b"777777"),      // a name of 256 KiB
        change(77, b"x"),           // a name without its end
        change(76, b"\0"),          // a name that ends early
        change(76, b"\xff"),        // a name that is not text
        change(65, b"00000000001"), // a directory with data
    ] {
        let error = refused(&files, Compression::DvZip, &body);
        assert!(
            matches!(
                error,
                Error::Archive(_) | Error::NotAFile(_) | Error::UnsafeName(_)
            ),
            "{error}"
        );
    }
}

#[test]
fn an_upload_stops_at_its_end_or_its_first_error() {
    let dir = tempfile::tempdir().unwrap();
    let files = [file("./hello.txt")];
    let new = || Upload::new(dir.path(), &files, Compression::DvZip, LIMITS).unwrap();
    let body = stored(HELLO);

    let mut upload = new();
    let (last, start) = body.split_last().unwrap();
    assert!(!upload.write(start).unwrap());
    assert!(upload.write(&[*last]).unwrap());
    drop(upload);
    assert!(is_empty(dir.path()), "dropped without finish");

    let mut upload = new();
    assert!(upload.write(b"\0\0\0\0").is_err());
    assert!(is_empty(dir.path()), "removed at the error");
    assert!(matches!(upload.write(&body), Err(Error::Refused)));
    assert!(matches!(upload.finish(), Err(Error::Refused)));
    assert!(is_empty(dir.path()));
}

#[test]
fn every_byte_changed_gives_a_file_or_an_error() {
    let files = [file("./hello.txt")];
    for good in [stored(HELLO), deflated_chunk(HELLO)] {
        for at in 0..good.len() {
            let mut bad = good.clone();
            bad[at] ^= 0x11;
            let dir = tempfile::tempdir().unwrap();
            if receive(dir.path(), &files, Compression::DvZip, &bad).is_err() {
                assert!(is_empty(dir.path()));
            }
        }
    }
}

#[cfg(windows)]
#[test]
fn refuses_names_windows_would_change() {
    for name in ["NUL", "con.txt", "a:b", "a.", "a ", "COM1"] {
        let body = stored(&archive(&[(&format!("./Trip/{name}"), FILE, b"x")]));
        let error = refused(&[folder("./Trip")], Compression::DvZip, &body);
        assert!(matches!(error, Error::UnsafeName(_)), "{name:?}: {error}");
    }
}

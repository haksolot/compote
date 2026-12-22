//! The /Discover and /Ask plists, from bytes written by hand. What is written is read back
//! with the plist crate, which shares no code with compote's reader.

use compote_airdrop::{
    AskFile, AskForm, AskRequest, AskResponse, DiscoverRequest, DiscoverResponse, Error, Offer,
};

/// A binary plist of these objects, the first being the root: the magic, the objects, the
/// table of their offsets (2 bytes each) and the trailer (references of 1 byte).
fn bplist(objects: &[&[u8]]) -> Vec<u8> {
    let mut out = b"bplist00".to_vec();
    let mut table = Vec::new();
    for object in objects {
        table.extend((out.len() as u16).to_be_bytes());
        out.extend(*object);
    }
    let table_at = out.len() as u64;
    out.extend(table);
    out.extend([0, 0, 0, 0, 0, 0, 2, 1]);
    out.extend((objects.len() as u64).to_be_bytes());
    out.extend(0u64.to_be_bytes());
    out.extend(table_at.to_be_bytes());
    out
}

/// The current form, for one photo.
const ASK: &[&[u8]] = &[
    b"\xd9\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c\x0d\x0e\x0f\x10\x11\x12",
    b"\x5aTransferID",
    b"\x5cTransferType",
    b"\x5f\x10\x12SenderComputerName",
    b"\x5f\x10\x0fSenderModelName",
    b"\x58SenderID",
    b"\x58BundleID",
    b"\x5f\x10\x13ConvertMediaFormats",
    b"\x55Files",
    b"\x55Items",
    b"\xd1\x13\x14",           // 10: the TransferID
    b"\xd1\x15\x16",           // 11: the TransferType
    b"\x63\x00Z\x00o\x00\xe9", // 12: UTF-16
    b"\x5bMacBook Pro",
    b"\x5c3fa9c01b22de",
    b"\x5f\x10\x10com.apple.finder",
    b"\x08",     // 16: false
    b"\xa1\x17", // 17: Files
    b"\xa0",     // 18: Items
    b"\x52id",
    b"\x5f\x10\x24A3F34E01-1234-5678-ABCD-EF0123456789",
    b"\x55files",
    b"\xd0",
    b"\xd6\x18\x19\x1a\x1b\x1c\x1d\x1e\x1f\x20\x21\x10\x10", // 23: the file
    b"\x58FileName",
    b"\x58FileType",
    b"\x58FileSize",
    b"\x5bFileBomPath",
    b"\x5f\x10\x0fFileIsDirectory",
    b"\x5f\x10\x19ShouldConvertMediaFormats",
    b"\x5dIMG_0049.HEIC",
    b"\x5bpublic.heic",
    b"\x12\x00\x02\x2a\x1d", // 32: 141853
    b"\x5f\x10\x0f./IMG_0049.HEIC",
];

/// The older form: no transfer, no size, no Items, and a number for ConvertMediaFormats.
const LEGACY_ASK: &[&[u8]] = &[
    b"\xd6\x01\x02\x03\x04\x05\x06\x07\x08\x09\x0a\x0b\x0c",
    b"\x5f\x10\x12SenderComputerName",
    b"\x5f\x10\x0fSenderModelName",
    b"\x58SenderID",
    b"\x58BundleID",
    b"\x5f\x10\x13ConvertMediaFormats",
    b"\x55Files",
    b"\x57Old Mac",
    b"\x5eMacBookPro14,1",
    b"\x5c3fa9c01b22de",
    b"\x5f\x10\x10com.apple.finder",
    b"\x08",
    b"\xa1\x0d",
    b"\xd5\x0e\x0f\x10\x11\x05\x12\x13\x14\x0b\x15", // 13: the file
    b"\x58FileName",
    b"\x58FileType",
    b"\x5bFileBomPath",
    b"\x5f\x10\x0fFileIsDirectory",
    b"\x59hello.txt",
    b"\x5f\x10\x11public.plain-text",
    b"\x5b./hello.txt",
    b"\x10\x00", // 21: 0
];

fn photo() -> AskRequest {
    AskRequest {
        form: AskForm::Current {
            transfer_id: "A3F34E01-1234-5678-ABCD-EF0123456789".into(),
        },
        sender_computer_name: "Zoé".into(),
        sender_model_name: "MacBook Pro".into(),
        sender_id: "3fa9c01b22de".into(),
        bundle_id: "com.apple.finder".into(),
        sender_record: None,
        file_icon: None,
        offer: Offer::Files(vec![AskFile {
            name: "IMG_0049.HEIC".into(),
            file_type: "public.heic".into(),
            size: Some(141853),
            path: "./IMG_0049.HEIC".into(),
            is_directory: false,
        }]),
    }
}

fn hello() -> AskRequest {
    AskRequest {
        form: AskForm::Legacy,
        sender_computer_name: "Old Mac".into(),
        sender_model_name: "MacBookPro14,1".into(),
        sender_id: "3fa9c01b22de".into(),
        bundle_id: "com.apple.finder".into(),
        sender_record: None,
        file_icon: None,
        offer: Offer::Files(vec![AskFile {
            name: "hello.txt".into(),
            file_type: "public.plain-text".into(),
            size: None,
            path: "./hello.txt".into(),
            is_directory: false,
        }]),
    }
}

/// `body` as XML without its head, spaces removed: keys in the order they were written.
fn xml(body: &[u8]) -> String {
    assert!(body.starts_with(b"bplist00"));
    let mut out = Vec::new();
    let mut value = plist::Value::from_reader(std::io::Cursor::new(body)).unwrap();
    sort(&mut value);
    value.to_writer_xml(&mut out).unwrap();
    let text: String = String::from_utf8(out)
        .unwrap()
        .lines()
        .map(str::trim)
        .collect();
    let start = text.find("<plist version=\"1.0\">").unwrap() + 21;
    text[start..].trim_end_matches("</plist>").to_owned()
}

fn sort(value: &mut plist::Value) {
    match value {
        plist::Value::Dictionary(d) => {
            d.sort_keys();
            d.values_mut().for_each(sort);
        }
        plist::Value::Array(a) => a.iter_mut().for_each(sort),
        _ => {}
    }
}

#[test]
fn reads_the_current_ask() {
    assert_eq!(AskRequest::from_bytes(&bplist(ASK)).unwrap(), photo());
}

#[test]
fn reads_the_older_ask() {
    assert_eq!(
        AskRequest::from_bytes(&bplist(LEGACY_ASK)).unwrap(),
        hello()
    );
}

#[test]
fn writes_the_current_ask() {
    assert_eq!(
        xml(&photo().to_bytes()),
        "<dict><key>BundleID</key><string>com.apple.finder</string>\
         <key>ConvertMediaFormats</key><false/>\
         <key>Files</key><array><dict>\
         <key>FileBomPath</key><string>./IMG_0049.HEIC</string>\
         <key>FileIsDirectory</key><false/>\
         <key>FileName</key><string>IMG_0049.HEIC</string>\
         <key>FileSize</key><integer>141853</integer>\
         <key>FileType</key><string>public.heic</string>\
         <key>ShouldConvertMediaFormats</key><false/></dict></array>\
         <key>Items</key><array/>\
         <key>SenderComputerName</key><string>Zoé</string>\
         <key>SenderID</key><string>3fa9c01b22de</string>\
         <key>SenderModelName</key><string>MacBook Pro</string>\
         <key>TransferID</key><dict><key>id</key>\
         <string>A3F34E01-1234-5678-ABCD-EF0123456789</string></dict>\
         <key>TransferType</key><dict><key>files</key><dict/></dict></dict>"
    );
}

#[test]
fn writes_the_older_ask() {
    assert_eq!(
        xml(&hello().to_bytes()),
        "<dict><key>BundleID</key><string>com.apple.finder</string>\
         <key>ConvertMediaFormats</key><false/>\
         <key>Files</key><array><dict>\
         <key>ConvertMediaFormats</key><integer>0</integer>\
         <key>FileBomPath</key><string>./hello.txt</string>\
         <key>FileIsDirectory</key><false/>\
         <key>FileName</key><string>hello.txt</string>\
         <key>FileType</key><string>public.plain-text</string></dict></array>\
         <key>SenderComputerName</key><string>Old Mac</string>\
         <key>SenderID</key><string>3fa9c01b22de</string>\
         <key>SenderModelName</key><string>MacBookPro14,1</string></dict>"
    );
}

#[test]
fn an_ask_can_offer_links() {
    let ask = AskRequest {
        offer: Offer::Links(vec!["https://example.com/a".into()]),
        file_icon: Some(vec![1, 2, 3]),
        sender_record: Some(vec![4]),
        ..photo()
    };
    let body = ask.to_bytes();
    assert_eq!(AskRequest::from_bytes(&body).unwrap(), ask);
    let xml = xml(&body);
    assert!(xml.contains("<key>TransferType</key><dict><key>links</key><dict/></dict>"));
    assert!(xml.contains("<key>Files</key><array/>"));
}

#[test]
fn reads_and_writes_discover() {
    // The older sender says nothing of itself, or gives only its record.
    assert_eq!(
        DiscoverRequest::from_bytes(&bplist(&[b"\xd0"])).unwrap(),
        DiscoverRequest::default()
    );
    let record = bplist(&[
        b"\xd1\x01\x02",
        b"\x5f\x10\x10SenderRecordData",
        b"\x43\x30\x82\x01",
    ]);
    assert_eq!(
        DiscoverRequest::from_bytes(&record).unwrap().sender_record,
        Some(vec![0x30, 0x82, 0x01])
    );
    let request = DiscoverRequest {
        sender_computer_name: Some("Test PC".into()),
        sender_model_name: Some("PC".into()),
        sender_id: Some("3fa9c01b22de".into()),
        sender_record: None,
    };
    assert_eq!(
        xml(&request.to_bytes()),
        "<dict><key>SenderComputerName</key><string>Test PC</string>\
         <key>SenderID</key><string>3fa9c01b22de</string>\
         <key>SenderModelName</key><string>PC</string></dict>"
    );
    assert_eq!(xml(&DiscoverRequest::default().to_bytes()), "<dict/>");

    // An unknown key with a null, a date and a uid in it does not matter.
    let response = bplist(&[
        b"\xd3\x01\x02\x03\x04\x05\x06",
        b"\x5aStatusCode",
        b"\x5f\x10\x14ReceiverComputerName",
        b"\x57Unknown",
        b"\x10\x64",
        b"\x5dMade-up Phone",
        b"\xa3\x07\x08\x09",
        b"\x00",
        b"\x33\x41\xc0\x00\x00\x00\x00\x00\x00",
        b"\x80\x01",
    ]);
    let expected = DiscoverResponse {
        status_code: Some(100),
        receiver_computer_name: Some("Made-up Phone".into()),
        ..Default::default()
    };
    assert_eq!(DiscoverResponse::from_bytes(&response).unwrap(), expected);
    assert_eq!(
        xml(&DiscoverResponse {
            receiver_model_name: Some("PC".into()),
            receiver_media_capabilities: Some(b"{\"Version\":1}".to_vec()),
            ..expected
        }
        .to_bytes()),
        "<dict><key>ReceiverComputerName</key><string>Made-up Phone</string>\
         <key>ReceiverMediaCapabilities</key><data>eyJWZXJzaW9uIjoxfQ==</data>\
         <key>ReceiverModelName</key><string>PC</string>\
         <key>StatusCode</key><integer>100</integer></dict>"
    );
}

#[test]
fn reads_and_writes_the_answer_to_an_ask() {
    let answer = AskResponse {
        receiver_computer_name: "Test PC".into(),
        receiver_model_name: "PC".into(),
    };
    let body = bplist(&[
        b"\xd2\x01\x02\x03\x04",
        b"\x5f\x10\x14ReceiverComputerName",
        b"\x5f\x10\x11ReceiverModelName",
        b"\x57Test PC",
        b"\x52PC",
    ]);
    assert_eq!(AskResponse::from_bytes(&body).unwrap(), answer);
    assert_eq!(
        xml(&answer.to_bytes()),
        "<dict><key>ReceiverComputerName</key><string>Test PC</string>\
         <key>ReceiverModelName</key><string>PC</string></dict>"
    );
}

/// ASK with the file's name and path replaced.
fn ask_for(name: &[u8], path: &[u8]) -> Vec<u8> {
    let string = |s: &[u8]| [&[0x5f, 0x10, s.len() as u8], s].concat();
    let (name, path) = (string(name), string(path));
    let mut objects = ASK.to_vec();
    objects[30] = &name;
    objects[33] = &path;
    bplist(&objects)
}

#[test]
fn an_ask_for_an_unsafe_name_is_refused() {
    assert!(AskRequest::from_bytes(&ask_for(b"a.txt", b"./a.txt")).is_ok());
    assert!(AskRequest::from_bytes(&ask_for(b"a.txt", b"./folder/a.txt")).is_ok());
    let hostile: &[(&[u8], &[u8])] = &[
        (b"../a.txt", b"./../a.txt"),
        (b"a.txt", b"./../a.txt"),
        (b"a.txt", b"/etc/a.txt"),
        (b"..", b"./.."),
        (b"a\x1b[2J", b"./a\x1b[2J"),
        // The file would not have the name the user is shown.
        (b"a.txt", b"./b.exe"),
        (b"a.txt", b"./x/y/a.txt"),
        (b"a.txt", b"a.txt"),
    ];
    for (name, path) in hostile {
        assert!(
            matches!(
                AskRequest::from_bytes(&ask_for(name, path)),
                Err(Error::UnsafeName(_))
            ),
            "{:?}",
            String::from_utf8_lossy(path)
        );
    }
    if cfg!(windows) {
        for name in ["NUL", "a:b", "a."] {
            let body = ask_for(name.as_bytes(), format!("./{name}").as_bytes());
            assert!(AskRequest::from_bytes(&body).is_err(), "{name}");
        }
    }
}

#[test]
fn an_ask_that_offers_nothing_or_both_is_refused() {
    let mut nothing = ASK.to_vec();
    nothing[17] = b"\xa0";
    assert!(AskRequest::from_bytes(&bplist(&nothing)).is_err());
    let mut both = ASK.to_vec();
    both[18] = b"\xa1\x0d";
    assert!(AskRequest::from_bytes(&bplist(&both)).is_err());
    let mut twice = ASK.to_vec();
    twice[17] = b"\xa2\x17\x17";
    assert!(matches!(
        AskRequest::from_bytes(&bplist(&twice)),
        Err(Error::Duplicate(_))
    ));
    let mut negative = ASK.to_vec();
    negative[32] = b"\x13\xff\xff\xff\xff\xff\xff\xff\xff";
    assert!(AskRequest::from_bytes(&bplist(&negative)).is_err());
}

#[test]
fn a_hostile_plist_is_refused() {
    let read = |body: &[u8]| DiscoverRequest::from_bytes(body).is_err();
    // Not a binary plist, or not whole.
    assert!(read(b""));
    assert!(read(b"<plist><dict/></plist>"));
    let good = bplist(ASK);
    for end in 0..good.len() {
        assert!(
            AskRequest::from_bytes(&good[..end]).is_err(),
            "cut at {end}"
        );
    }
    // Not a dictionary; a string longer than the body; a reference to nothing.
    assert!(read(&bplist(&[b"\xa0"])));
    assert!(read(&bplist(&[
        b"\xd1\x01\x02",
        b"\x51a",
        b"\x5f\x13\x7f\xff\xff\xff\xff\xff\xff\xff"
    ])));
    assert!(read(&bplist(&[b"\xd1\x01\x09", b"\x51a"])));
    assert!(read(&bplist(&[
        b"\xaf\x13\xff\xff\xff\xff\xff\xff\xff\xff"
    ])));
    // An array that holds itself.
    assert!(read(&bplist(&[b"\xd1\x01\x02", b"\x51a", b"\xa1\x02"])));
    // 24 arrays that each hold the next one 16 times: 16^24 values in a few hundred bytes.
    let arrays: Vec<Vec<u8>> = (0..24u8)
        .map(|i| [&[0xaf, 0x10, 0x10][..], &[i + 3; 16]].concat())
        .collect();
    let mut bomb: Vec<&[u8]> = vec![b"\xd1\x01\x02", b"\x51a"];
    bomb.extend(arrays.iter().map(Vec::as_slice));
    bomb.push(b"\x08");
    assert!(read(&bplist(&bomb)));
    // The same with one long string, 60000 times: the bytes count too.
    let long = [&b"\x5f\x11\x3a\x98"[..], &[b'x'; 15000]].concat();
    let refs = [&b"\xaf\x11\xea\x60"[..], &[1; 60000]].concat();
    assert!(read(&bplist(&[b"\xd1\x01\x02", &long, &refs])));
    // Every byte, changed: an answer or an error, never a panic.
    for i in 0..good.len() {
        for flip in [0x01, 0x80, 0xff] {
            let mut bad = good.clone();
            bad[i] ^= flip;
            let _ = AskRequest::from_bytes(&bad);
        }
    }
}

/// 200000 arrays in one another: what follows the nesting by recursion runs out of stack.
#[test]
fn a_deep_plist_is_refused() {
    let count = 200_000u32;
    let mut body = b"bplist00\xd1\x00\x00\x00\x01\x00\x00\x00\x02\x51a".to_vec();
    let mut table: Vec<u8> = [8u32, 17].iter().flat_map(|o| o.to_be_bytes()).collect();
    for i in 0..count {
        table.extend((body.len() as u32).to_be_bytes());
        body.push(0xa1);
        body.extend((i + 3).to_be_bytes());
    }
    table.extend((body.len() as u32).to_be_bytes());
    body.push(0x08);
    let table_at = body.len() as u64;
    body.extend(table);
    body.extend([0, 0, 0, 0, 0, 0, 4, 4]);
    body.extend((u64::from(count) + 3).to_be_bytes());
    body.extend(0u64.to_be_bytes());
    body.extend(table_at.to_be_bytes());
    assert!(DiscoverRequest::from_bytes(&body).is_err());
}

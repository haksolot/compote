//! The xar container of a `.xip`: a fixed header, a zlib-compressed XML table of contents,
//! then the heap the files' data lives in.

use std::io::{Read, Seek, SeekFrom};

use anyhow::{Context, Result, bail, ensure};

const MAGIC: &[u8; 4] = b"xar!";
const HEADER_LEN: usize = 28;

/// A file of the archive and where its data lies in the input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct XarFile {
    /// Path inside the archive, `/`-separated.
    pub name: String,
    /// Absolute offset of the data in the input.
    pub offset: u64,
    /// Bytes stored in the heap.
    pub length: u64,
    /// Bytes once decoded.
    pub size: u64,
    /// `style` of `<encoding>`, e.g. `application/octet-stream`.
    pub encoding: String,
}

/// Reads the header and the table of contents and lists the files of the archive.
pub fn read_files<R: Read + Seek>(input: &mut R) -> Result<Vec<XarFile>> {
    input.seek(SeekFrom::Start(0))?;
    let mut header = [0u8; HEADER_LEN];
    input
        .read_exact(&mut header)
        .context("The file is too short to be a xip")?;
    ensure!(
        &header[..4] == MAGIC,
        "Not a xip file (no xar! magic at the start)"
    );
    let header_size = u16::from_be_bytes([header[4], header[5]]) as u64;
    let toc_compressed = u64::from_be_bytes(header[8..16].try_into().unwrap());
    let toc_uncompressed = u64::from_be_bytes(header[16..24].try_into().unwrap());
    ensure!(
        header_size >= HEADER_LEN as u64,
        "Bad xar header size {header_size}"
    );
    ensure!(
        toc_compressed < 64 << 20 && toc_uncompressed < 256 << 20,
        "Implausible xar table of contents ({toc_compressed} bytes compressed)"
    );
    input.seek(SeekFrom::Start(header_size))?;
    let mut compressed = vec![0u8; toc_compressed as usize];
    input
        .read_exact(&mut compressed)
        .context("Truncated xar table of contents")?;
    let mut toc = String::with_capacity(toc_uncompressed as usize);
    flate2::read::ZlibDecoder::new(&compressed[..])
        // Never more than it said.
        .take(toc_uncompressed)
        .read_to_string(&mut toc)
        .context("Could not inflate the xar table of contents")?;
    parse_toc(&toc, header_size + toc_compressed)
}

/// Lists the files of a table of contents whose heap starts at `heap_start`.
pub fn parse_toc(toc: &str, heap_start: u64) -> Result<Vec<XarFile>> {
    #[derive(Default)]
    struct Partial {
        name: Option<String>,
        offset: Option<u64>,
        length: Option<u64>,
        size: Option<u64>,
        encoding: String,
        is_file: bool,
    }
    // Directories nest <file> elements, so names are joined along the stack.
    let mut stack: Vec<Partial> = Vec::new();
    let mut names: Vec<String> = Vec::new();
    let mut path: Vec<&str> = Vec::new();
    let mut files = Vec::new();
    let mut text = String::new();

    for token in tokens(toc)? {
        match token {
            Token::Text(t) => text.push_str(t),
            Token::Open {
                name,
                attrs,
                closed,
            } => {
                text.clear();
                if name == "file" {
                    stack.push(Partial::default());
                    names.push(String::new());
                }
                if name == "encoding"
                    && path.last() == Some(&"data")
                    && let Some(file) = stack.last_mut()
                {
                    file.encoding = attribute(attrs, "style").unwrap_or_default();
                }
                if !closed {
                    path.push(name);
                }
            }
            Token::Close(name) => {
                ensure!(
                    path.pop() == Some(name),
                    "Malformed xar table of contents at </{name}>"
                );
                let parent = path.last().copied();
                let value = unescape(text.trim());
                if let Some(file) = stack.last_mut() {
                    match (parent, name) {
                        (Some("file"), "name") => {
                            *names.last_mut().unwrap() = value.clone();
                            file.name = Some(value);
                        }
                        (Some("file"), "type") => file.is_file = value == "file",
                        (Some("data"), "offset") => file.offset = Some(value.parse()?),
                        (Some("data"), "length") => file.length = Some(value.parse()?),
                        (Some("data"), "size") => file.size = Some(value.parse()?),
                        _ => {}
                    }
                }
                if name == "file" {
                    let file = stack.pop().unwrap();
                    let full = names.join("/");
                    names.pop();
                    if file.is_file {
                        file.name.context("A xar file has no name")?;
                        files.push(XarFile {
                            name: full,
                            offset: file
                                .offset
                                .context("A xar file has no data offset")?
                                .checked_add(heap_start)
                                .context("Implausible xar data offset")?,
                            length: file.length.context("A xar file has no data length")?,
                            size: file.size.or(file.length).unwrap_or(0),
                            encoding: file.encoding,
                        });
                    }
                }
                text.clear();
            }
        }
    }
    Ok(files)
}

enum Token<'a> {
    Open {
        name: &'a str,
        attrs: &'a str,
        closed: bool,
    },
    Close(&'a str),
    Text(&'a str),
}

/// Splits machine-written XML into tags and text. Comments, processing instructions and
/// doctype are skipped; there is no CDATA in a xar table of contents.
fn tokens(xml: &str) -> Result<Vec<Token<'_>>> {
    let mut out = Vec::new();
    let mut rest = xml;
    while !rest.is_empty() {
        let Some(start) = rest.find('<') else {
            out.push(Token::Text(rest));
            break;
        };
        if start > 0 {
            out.push(Token::Text(&rest[..start]));
        }
        rest = &rest[start..];
        if let Some(body) = rest.strip_prefix("<!--") {
            let end = body.find("-->").context("Unterminated XML comment")?;
            rest = &body[end + 3..];
            continue;
        }
        let end = rest.find('>').context("Unterminated XML tag")?;
        let tag = &rest[1..end];
        rest = &rest[end + 1..];
        if tag.starts_with('?') || tag.starts_with('!') {
            continue;
        }
        if let Some(name) = tag.strip_prefix('/') {
            out.push(Token::Close(name.trim()));
            continue;
        }
        let (tag, closed) = match tag.strip_suffix('/') {
            Some(t) => (t, true),
            None => (tag, false),
        };
        let split = tag.find(char::is_whitespace).unwrap_or(tag.len());
        out.push(Token::Open {
            name: &tag[..split],
            attrs: &tag[split..],
            closed,
        });
    }
    Ok(out)
}

fn attribute(attrs: &str, key: &str) -> Option<String> {
    let mut rest = attrs;
    while let Some(eq) = rest.find('=') {
        let name = rest[..eq].trim();
        let after = rest[eq + 1..].trim_start();
        let quote = after.chars().next()?;
        if quote != '"' && quote != '\'' {
            return None;
        }
        let close = after[1..].find(quote)?;
        let value = &after[1..1 + close];
        if name == key {
            return Some(unescape(value));
        }
        rest = &after[close + 2..];
    }
    None
}

fn unescape(s: &str) -> String {
    if !s.contains('&') {
        return s.to_owned();
    }
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

/// The `Content` file of a xip: the pbzx stream with the archive.
pub fn content(files: &[XarFile]) -> Result<&XarFile> {
    let Some(file) = files.iter().find(|f| f.name == "Content") else {
        bail!("Not a xip file (no Content in the xar archive)")
    };
    ensure!(
        file.encoding.is_empty() || file.encoding == "application/octet-stream",
        "Unsupported encoding {} for the xip Content",
        file.encoding
    );
    Ok(file)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::{Cursor, Write};

    /// The table of contents of Xcode_27.3.xip, certificates left out.
    const TOC: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><xar><toc><creation-time>2026-11-30T07:17:25</creation-time><checksum style="sha1"><offset>0</offset><size>20</size></checksum><signature style="RSA"><offset>20</offset><size>256</size></signature><file id="2"><data><length>301</length><offset>2072500364</offset><size>389</size><encoding style="application/x-bzip2"></encoding><extracted-checksum style="sha1">24db</extracted-checksum></data><mtime>2026-11-30T07:15:13Z</mtime><type>file</type><name>Metadata</name></file><file id="1"><data><length>2072500088</length><encoding style="application/octet-stream"></encoding><offset>276</offset><size>2072500088</size></data><type>file</type><name>Content</name></file></toc></xar>"#;

    #[test]
    fn parses_the_xip_table_of_contents() {
        let files = parse_toc(TOC, 28 + 3907).unwrap();
        assert_eq!(files.len(), 2);
        let content = content(&files).unwrap();
        assert_eq!(content.offset, 28 + 3907 + 276);
        assert_eq!(content.length, 2_072_500_088);
        assert_eq!(content.encoding, "application/octet-stream");
        assert_eq!(files[0].name, "Metadata");
        assert_eq!(files[0].encoding, "application/x-bzip2");
    }

    #[test]
    fn joins_nested_names_and_skips_directories() {
        let toc = r#"<xar><toc><file id="1"><type>directory</type><name>a &amp; b</name><file id="2"><data><offset>5</offset><length>3</length><encoding style="application/octet-stream"/></data><type>file</type><name>c</name></file></file></toc></xar>"#;
        let files = parse_toc(toc, 100).unwrap();
        assert_eq!(
            files,
            vec![XarFile {
                name: "a & b/c".into(),
                offset: 105,
                length: 3,
                size: 3,
                encoding: "application/octet-stream".into(),
            }]
        );
    }

    /// A xar archive with one stored file named `Content`.
    pub fn xar_with_content(content: &[u8]) -> Vec<u8> {
        let toc = format!(
            r#"<?xml version="1.0"?><xar><toc><file id="1"><data><length>{0}</length><encoding style="application/octet-stream"/><offset>0</offset><size>{0}</size></data><type>file</type><name>Content</name></file></toc></xar>"#,
            content.len()
        );
        let mut z = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
        z.write_all(toc.as_bytes()).unwrap();
        let toc_z = z.finish().unwrap();
        let mut out = Vec::new();
        out.extend_from_slice(b"xar!");
        out.extend_from_slice(&28u16.to_be_bytes());
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&(toc_z.len() as u64).to_be_bytes());
        out.extend_from_slice(&(toc.len() as u64).to_be_bytes());
        out.extend_from_slice(&0u32.to_be_bytes());
        out.extend_from_slice(&toc_z);
        out.extend_from_slice(content);
        out
    }

    #[test]
    fn reads_header_and_inflates_toc() {
        let xar = xar_with_content(b"hello");
        let files = read_files(&mut Cursor::new(&xar)).unwrap();
        let content = content(&files).unwrap();
        assert_eq!(
            &xar[content.offset as usize..][..content.length as usize],
            b"hello"
        );
    }

    #[test]
    fn rejects_other_files() {
        let error = read_files(&mut Cursor::new(
            b"PK\x03\x04 this is a zip file, not a xip file",
        ))
        .unwrap_err();
        assert!(error.to_string().contains("xar!"), "{error}");
    }
}

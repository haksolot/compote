//! The binary plists of `/Discover` and `/Ask`.
//!
//! Keys that are not known are ignored, and a missing key is refused only when the message
//! means nothing without it: a sender that is a little different still gets a prompt.

use plist::Dictionary;

use crate::{
    Error,
    bplist::{self, Dict, Value},
    names::Platform,
    receive,
};

/// What a sender says of itself to be allowed to see a receiver. Every field may be absent.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoverRequest {
    /// The record Apple signs for an Apple ID. compote has none; a receiver open to
    /// everyone does not ask for it.
    pub sender_record: Option<Vec<u8>>,
    pub sender_computer_name: Option<String>,
    pub sender_model_name: Option<String>,
    pub sender_id: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoverResponse {
    /// 100 when open to everyone, 200 when the sender is a contact, 401 when it may not see
    /// the receiver. Can be absent from an answer that is a yes.
    pub status_code: Option<i64>,
    /// Present exactly when the sender may show this receiver.
    pub receiver_computer_name: Option<String>,
    pub receiver_model_name: Option<String>,
    /// JSON, not a plist, such as `{"Version": 1}`. Without codecs in it, photos should come
    /// in common formats. Unverified.
    pub receiver_media_capabilities: Option<Vec<u8>>,
    pub receiver_record: Option<Vec<u8>>,
}

/// The two forms of an `/Ask`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskForm {
    /// The one to send. The id is a UUID in upper case, new for each transfer, repeated in
    /// the `TransferID` header of the `/Upload`.
    Current { transfer_id: String },
    /// What older systems send. iOS 18 and later may accept it without asking the user, then
    /// drop the upload.
    Legacy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskFile {
    pub name: String,
    /// A uniform type identifier such as `public.jpeg`, `public.data` when unknown.
    pub file_type: String,
    /// Uncompressed. The legacy form has none.
    pub size: Option<u64>,
    /// Where it is in the archive: `./<name>`, or `./<folder>/<name>` for a file that comes
    /// alone in a folder of no interest.
    pub path: String,
    pub is_directory: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offer {
    Files(Vec<AskFile>),
    /// Links are complete once accepted: no `/Upload` follows.
    Links(Vec<String>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskRequest {
    pub form: AskForm,
    pub sender_computer_name: String,
    pub sender_model_name: String,
    pub sender_id: String,
    /// The app it is sent from, such as `com.apple.finder`.
    pub bundle_id: String,
    pub sender_record: Option<Vec<u8>>,
    /// A preview, in JPEG 2000.
    pub file_icon: Option<Vec<u8>>,
    pub offer: Offer,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AskResponse {
    pub receiver_computer_name: String,
    pub receiver_model_name: String,
}

impl DiscoverRequest {
    pub fn from_bytes(body: &[u8]) -> Result<Self, Error> {
        let mut dict = read(body)?;
        Ok(Self {
            sender_record: data(&mut dict, "SenderRecordData")?,
            sender_computer_name: string(&mut dict, "SenderComputerName")?,
            sender_model_name: string(&mut dict, "SenderModelName")?,
            sender_id: string(&mut dict, "SenderID")?,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut dict = Dictionary::new();
        put_data(&mut dict, "SenderRecordData", &self.sender_record);
        put(&mut dict, "SenderComputerName", &self.sender_computer_name);
        put(&mut dict, "SenderModelName", &self.sender_model_name);
        put(&mut dict, "SenderID", &self.sender_id);
        write(dict)
    }
}

impl DiscoverResponse {
    pub fn from_bytes(body: &[u8]) -> Result<Self, Error> {
        let mut dict = read(body)?;
        Ok(Self {
            status_code: match dict.remove("StatusCode") {
                None => None,
                Some(Value::Int(code)) => Some(code),
                Some(_) => return Err(Error::Message("StatusCode is not an integer")),
            },
            receiver_computer_name: string(&mut dict, "ReceiverComputerName")?,
            receiver_model_name: string(&mut dict, "ReceiverModelName")?,
            receiver_media_capabilities: data(&mut dict, "ReceiverMediaCapabilities")?,
            receiver_record: data(&mut dict, "ReceiverRecordData")?,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut dict = Dictionary::new();
        put(&mut dict, "StatusCode", &self.status_code);
        put(
            &mut dict,
            "ReceiverComputerName",
            &self.receiver_computer_name,
        );
        put(&mut dict, "ReceiverModelName", &self.receiver_model_name);
        put_data(
            &mut dict,
            "ReceiverMediaCapabilities",
            &self.receiver_media_capabilities,
        );
        put_data(&mut dict, "ReceiverRecordData", &self.receiver_record);
        write(dict)
    }
}

impl AskRequest {
    /// Also refuses files whose names or paths are not safe to write here, or whose path
    /// does not end with the name the user is asked about.
    pub fn from_bytes(body: &[u8]) -> Result<Self, Error> {
        let mut dict = read(body)?;
        let form = match dict.remove("TransferID") {
            None => AskForm::Legacy,
            Some(Value::Dict(mut id)) => AskForm::Current {
                transfer_id: string(&mut id, "id")?
                    .ok_or(Error::Message("TransferID without an id"))?,
            },
            Some(_) => return Err(Error::Message("TransferID is not a dictionary")),
        };
        let files = array(&mut dict, "Files")?
            .into_iter()
            .map(AskFile::from_value)
            .collect::<Result<Vec<_>, _>>()?;
        let links = array(&mut dict, "Items")?
            .into_iter()
            .map(|item| match item {
                Value::String(link) => Ok(link),
                _ => Err(Error::Message("an item is not a string")),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let offer = match (files.is_empty(), links.is_empty()) {
            (false, true) => {
                receive::listed(&files, Platform::HOST)?;
                Offer::Files(files)
            }
            (true, false) => Offer::Links(links),
            (true, true) => return Err(Error::Message("nothing is offered")),
            (false, false) => return Err(Error::Message("both files and links are offered")),
        };
        let mut text = |key| Ok::<_, Error>(string(&mut dict, key)?.unwrap_or_default());
        Ok(Self {
            form,
            sender_computer_name: text("SenderComputerName")?,
            sender_model_name: text("SenderModelName")?,
            sender_id: text("SenderID")?,
            bundle_id: text("BundleID")?,
            sender_record: data(&mut dict, "SenderRecordData")?,
            file_icon: data(&mut dict, "FileIcon")?,
            offer,
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let (files, links) = match &self.offer {
            Offer::Files(files) => (files.as_slice(), &[][..]),
            Offer::Links(links) => (&[][..], links.as_slice()),
        };
        let current = matches!(self.form, AskForm::Current { .. });
        let mut dict = Dictionary::new();
        if let AskForm::Current { transfer_id } = &self.form {
            let mut id = Dictionary::new();
            id.insert("id".into(), transfer_id.clone().into());
            dict.insert("TransferID".into(), id.into());
            let mut kind = Dictionary::new();
            let name = if links.is_empty() { "files" } else { "links" };
            kind.insert(name.into(), Dictionary::new().into());
            dict.insert("TransferType".into(), kind.into());
        }
        for (key, text) in [
            ("SenderComputerName", &self.sender_computer_name),
            ("SenderModelName", &self.sender_model_name),
            ("SenderID", &self.sender_id),
            ("BundleID", &self.bundle_id),
        ] {
            dict.insert(key.into(), text.clone().into());
        }
        dict.insert("ConvertMediaFormats".into(), false.into());
        put_data(&mut dict, "SenderRecordData", &self.sender_record);
        put_data(&mut dict, "FileIcon", &self.file_icon);
        // The older form has only the list it needs. For links that is unverified.
        if current || !files.is_empty() {
            let files = files.iter().map(|file| file.to_value(current)).collect();
            dict.insert("Files".into(), plist::Value::Array(files));
        }
        if current || !links.is_empty() {
            let links = links.iter().map(|link| link.clone().into()).collect();
            dict.insert("Items".into(), plist::Value::Array(links));
        }
        write(dict)
    }
}

impl AskFile {
    fn from_value(value: Value) -> Result<Self, Error> {
        let Value::Dict(mut dict) = value else {
            return Err(Error::Message("a file is not a dictionary"));
        };
        let name = string(&mut dict, "FileName")?.ok_or(Error::Message("a file has no name"))?;
        Ok(Self {
            file_type: string(&mut dict, "FileType")?.unwrap_or_else(|| "public.data".into()),
            size: match dict.remove("FileSize") {
                None => None,
                Some(Value::Int(size)) => {
                    Some(u64::try_from(size).map_err(|_| Error::Message("a size is negative"))?)
                }
                Some(_) => return Err(Error::Message("a size is not an integer")),
            },
            path: string(&mut dict, "FileBomPath")?.unwrap_or_else(|| format!("./{name}")),
            is_directory: match dict.remove("FileIsDirectory") {
                None => false,
                Some(Value::Bool(is_directory)) => is_directory,
                Some(_) => return Err(Error::Message("FileIsDirectory is not a boolean")),
            },
            name,
        })
    }

    fn to_value(&self, current: bool) -> plist::Value {
        let mut dict = Dictionary::new();
        dict.insert("FileName".into(), self.name.clone().into());
        dict.insert("FileType".into(), self.file_type.clone().into());
        dict.insert("FileBomPath".into(), self.path.clone().into());
        dict.insert("FileIsDirectory".into(), self.is_directory.into());
        if current {
            dict.insert("FileSize".into(), self.size.unwrap_or(0).into());
            dict.insert("ShouldConvertMediaFormats".into(), false.into());
        } else {
            dict.insert("ConvertMediaFormats".into(), 0.into());
        }
        dict.into()
    }
}

impl AskResponse {
    pub fn from_bytes(body: &[u8]) -> Result<Self, Error> {
        let mut dict = read(body)?;
        Ok(Self {
            receiver_computer_name: string(&mut dict, "ReceiverComputerName")?.unwrap_or_default(),
            receiver_model_name: string(&mut dict, "ReceiverModelName")?.unwrap_or_default(),
        })
    }

    pub fn to_bytes(&self) -> Vec<u8> {
        let mut dict = Dictionary::new();
        dict.insert(
            "ReceiverComputerName".into(),
            self.receiver_computer_name.clone().into(),
        );
        dict.insert(
            "ReceiverModelName".into(),
            self.receiver_model_name.clone().into(),
        );
        write(dict)
    }
}

fn read(body: &[u8]) -> Result<Dict, Error> {
    match bplist::read(body)? {
        Value::Dict(dict) => Ok(dict),
        _ => Err(Error::Message("not a dictionary")),
    }
}

fn string(dict: &mut Dict, key: &str) -> Result<Option<String>, Error> {
    match dict.remove(key) {
        None => Ok(None),
        Some(Value::String(text)) => Ok(Some(text)),
        Some(_) => Err(Error::Message("a name or an id is not a string")),
    }
}

fn data(dict: &mut Dict, key: &str) -> Result<Option<Vec<u8>>, Error> {
    match dict.remove(key) {
        None => Ok(None),
        Some(Value::Data(data)) => Ok(Some(data)),
        Some(_) => Err(Error::Message("a record or a picture is not data")),
    }
}

fn array(dict: &mut Dict, key: &str) -> Result<Vec<Value>, Error> {
    match dict.remove(key) {
        None => Ok(Vec::new()),
        Some(Value::Array(array)) => Ok(array),
        Some(_) => Err(Error::Message("Files or Items is not an array")),
    }
}

fn put<T: Clone + Into<plist::Value>>(dict: &mut Dictionary, key: &str, value: &Option<T>) {
    if let Some(value) = value {
        dict.insert(key.into(), value.clone().into());
    }
}

/// Apart from [`put`]: a `Vec<u8>` is not a plist value by itself.
fn put_data(dict: &mut Dictionary, key: &str, value: &Option<Vec<u8>>) {
    put(dict, key, &value.clone().map(plist::Value::Data));
}

fn write(dict: Dictionary) -> Vec<u8> {
    let mut body = Vec::new();
    plist::Value::Dictionary(dict)
        .to_writer_binary(&mut body)
        .expect("a dictionary of strings, data and numbers is written to memory");
    body
}

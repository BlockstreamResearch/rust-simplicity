// SPDX-License-Identifier: CC0-1.0

//! The object, its JSON form and its binary form.
//!
//! The JSON form is read by [`Object::from_json`]. It is not written yet.
//!
//! The binary form is the magic bytes followed by a map of fields, which ends
//! with a zero byte. No fields are defined yet, so the map is always empty and
//! the binary form does not carry the body or the schemas.

use std::collections::BTreeSet;
use std::path::Path;
use std::sync::Arc;
use std::{fmt, fs, io};

use base64::Engine as _;
use serde::Deserialize;
use simplicity::types::Final;
use simplicity::Cmr;

use crate::type_text::{self, TypeTextError};
use crate::ProgramBuilder;

/// The bytes the binary form of every object starts with.
pub const MAGIC: [u8; 4] = *b"SOF\0";

/// The byte that ends the map of fields.
const SEPARATOR: u8 = 0x00;

/// The version of the JSON form that this crate reads.
const JSON_VERSION: u64 = 0;

/// How the parameter values get into the program.
///
/// The strategy changes the CMR of the program, and so its address. The object
/// dictates it, because the body is compiled for one strategy.
#[non_exhaustive]
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum BindStrategy {
    /// The values are written into the program as constants, in front of the
    /// body: `comp (scribe p) f`.
    #[default]
    Const,
}

/// A parameter of an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    name: String,
    ty: Arc<Final>,
}

impl Param {
    /// The name, as the source spells it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The Simplicity type of the value.
    pub fn ty(&self) -> &Arc<Final> {
        &self.ty
    }
}

/// A witness of an object.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Witness {
    name: String,
    ty: Arc<Final>,
}

impl Witness {
    /// The name, as the source spells it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The Simplicity type of the value.
    pub fn ty(&self) -> &Arc<Final> {
        &self.ty
    }
}

/// A Simplicity object: a compiled contract whose parameters are not filled
/// in yet.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Object {
    jet_set: String,
    body: Vec<u8>,
    body_cmr: Option<Cmr>,
    params: Vec<Param>,
    witnesses: Vec<Witness>,
}

/// The JSON form of an object. Fields that this crate does not know are
/// ignored.
#[derive(Deserialize)]
struct ObjectJson {
    sof_json: u64,
    jet_set: JetSetJson,
    body: String,
    body_cmr: String,
    params: Vec<DeclJson>,
    witnesses: Vec<DeclJson>,
}

#[derive(Deserialize)]
struct JetSetJson {
    name: String,
}

#[derive(Deserialize)]
struct DeclJson {
    name: String,
    #[serde(rename = "type")]
    ty: String,
}

impl DeclJson {
    fn parse(self) -> Result<(String, Arc<Final>), Error> {
        if !is_name(&self.name) {
            return Err(Error::Name(self.name));
        }
        match type_text::parse(&self.ty) {
            Ok(ty) => Ok((self.name, ty)),
            Err(error) => Err(Error::Type {
                name: self.name,
                error,
            }),
        }
    }
}

/// Whether the text matches `[A-Za-z_][A-Za-z0-9_]*`.
fn is_name(s: &str) -> bool {
    let mut bytes = s.bytes();
    matches!(bytes.next(), Some(b) if b.is_ascii_alphabetic() || b == b'_')
        && bytes.all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

impl Object {
    /// Creates an empty object.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads an object from its JSON form.
    ///
    /// This checks the form of each field. It does not decode the body, so it
    /// accepts an object for a jet set that this build does not have:
    /// [`ProgramBuilder::finish`] decodes the body and checks it against the
    /// body CMR and the witnesses.
    pub fn from_json(s: &str) -> Result<Self, Error> {
        let json: ObjectJson = serde_json::from_str(s).map_err(Error::Json)?;
        if json.sof_json != JSON_VERSION {
            return Err(Error::JsonVersion(json.sof_json));
        }
        let body = base64::engine::general_purpose::STANDARD
            .decode(&json.body)
            .map_err(Error::Base64)?;
        let body_cmr = json
            .body_cmr
            .parse::<Cmr>()
            .map_err(|_| Error::BodyCmr(json.body_cmr))?;

        let mut names = BTreeSet::new();
        let mut params = Vec::with_capacity(json.params.len());
        for decl in json.params {
            let (name, ty) = decl.parse()?;
            if !names.insert(name.clone()) {
                return Err(Error::DuplicateParam(name));
            }
            params.push(Param { name, ty });
        }
        let mut witnesses = Vec::with_capacity(json.witnesses.len());
        for decl in json.witnesses {
            let (name, ty) = decl.parse()?;
            witnesses.push(Witness { name, ty });
        }

        Ok(Object {
            jet_set: json.jet_set.name,
            body,
            body_cmr: Some(body_cmr),
            params,
            witnesses,
        })
    }

    /// The name of the jet set that the body uses, such as `bitcoin`.
    pub fn jet_set(&self) -> &str {
        &self.jet_set
    }

    /// The body in Simplicity's bit encoding, without witness data.
    pub fn body(&self) -> &[u8] {
        &self.body
    }

    /// The CMR that the object claims for its body.
    pub fn body_cmr(&self) -> Option<Cmr> {
        self.body_cmr
    }

    /// The parameters. Their order is the order of the body's input.
    pub fn params(&self) -> &[Param] {
        &self.params
    }

    /// The witnesses, one for each witness node of the body, in the order the
    /// nodes are filled.
    pub fn witnesses(&self) -> &[Witness] {
        &self.witnesses
    }

    /// The strategy that programs built from this object use.
    ///
    /// Not stored in the object yet: every object uses
    /// [`BindStrategy::Const`].
    pub fn bind_strategy(&self) -> BindStrategy {
        BindStrategy::Const
    }

    /// Starts building a program from this object.
    pub fn builder(&self) -> ProgramBuilder<'_> {
        ProgramBuilder::new(self)
    }

    /// Reads an object from its binary form.
    ///
    /// The reader must end where the object ends.
    pub fn read_from<R: io::Read>(mut reader: R) -> Result<Self, Error> {
        let mut magic = [0u8; 4];
        reader.read_exact(&mut magic)?;
        if magic != MAGIC {
            return Err(Error::BadMagic(magic));
        }

        let mut byte = [0u8; 1];
        reader.read_exact(&mut byte)?;
        if byte[0] != SEPARATOR {
            return Err(Error::UnknownField);
        }

        if reader.read(&mut byte)? != 0 {
            return Err(Error::TrailingBytes);
        }

        Ok(Object::default())
    }

    /// Writes the binary form of the object.
    ///
    /// No fields are defined in the binary form yet, so this writes an empty
    /// object whatever the object holds.
    pub fn write_to<W: io::Write>(&self, mut writer: W) -> io::Result<()> {
        writer.write_all(&MAGIC)?;
        writer.write_all(&[SEPARATOR])
    }

    /// Decodes an object from its binary form.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        Self::read_from(bytes)
    }

    /// Encodes the object in its binary form.
    pub fn to_bytes(&self) -> Vec<u8> {
        let mut bytes = Vec::new();
        self.write_to(&mut bytes)
            .expect("writing to a Vec never fails");
        bytes
    }

    /// Loads an object in its binary form from disk.
    pub fn load<P: AsRef<Path>>(path: P) -> Result<Self, Error> {
        Self::from_bytes(&fs::read(path)?)
    }

    /// Saves the object in its binary form to disk, replacing any file
    /// already there.
    pub fn save<P: AsRef<Path>>(&self, path: P) -> io::Result<()> {
        fs::write(path, self.to_bytes())
    }
}

/// Error reading an object.
#[non_exhaustive]
#[derive(Debug)]
pub enum Error {
    /// I/O error, including an input that ends early.
    Io(io::Error),
    /// The input does not start with [`MAGIC`].
    BadMagic([u8; 4]),
    /// The input has a field this version does not know.
    UnknownField,
    /// The input continues after the end of the object.
    TrailingBytes,
    /// The input is not JSON, or a required field is missing or has the
    /// wrong JSON type.
    Json(serde_json::Error),
    /// The JSON form has a version this crate does not read.
    JsonVersion(u64),
    /// The body is not base64.
    Base64(base64::DecodeError),
    /// The body CMR is not 32 bytes of hex.
    BodyCmr(String),
    /// A parameter or witness name has a character that names cannot have.
    Name(String),
    /// Two parameters have the same name.
    DuplicateParam(String),
    /// The type of a parameter or witness is not a type in canonical text
    /// form.
    Type {
        /// Name of the parameter or witness.
        name: String,
        /// What is wrong with its type.
        error: TypeTextError,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        match self {
            Error::Io(ref e) => fmt::Display::fmt(e, f),
            Error::BadMagic(magic) => write!(f, "not an object: bad magic {:02x?}", magic),
            Error::UnknownField => f.write_str("object has an unknown field"),
            Error::TrailingBytes => f.write_str("bytes after the end of the object"),
            Error::Json(ref e) => fmt::Display::fmt(e, f),
            Error::JsonVersion(version) => write!(
                f,
                "object has JSON version {}, expected {}",
                version, JSON_VERSION
            ),
            Error::Base64(ref e) => write!(f, "body is not base64: {}", e),
            Error::BodyCmr(s) => write!(f, "body CMR `{}` is not 32 bytes of hex", s),
            Error::Name(name) => write!(f, "`{}` is not a parameter or witness name", name),
            Error::DuplicateParam(name) => write!(f, "two parameters are named `{}`", name),
            Error::Type { name, error } => write!(f, "type of `{}`: {}", name, error),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Io(ref e) => Some(e),
            Error::Json(ref e) => Some(e),
            Error::Base64(ref e) => Some(e),
            Error::Type { ref error, .. } => Some(error),
            Error::BadMagic(..)
            | Error::UnknownField
            | Error::TrailingBytes
            | Error::JsonVersion(..)
            | Error::BodyCmr(..)
            | Error::Name(..)
            | Error::DuplicateParam(..) => None,
        }
    }
}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A hash lock with a key, compiled with the Bitcoin jets: the coins move
    /// if the spender reveals a preimage of `lock` and `owner` signs.
    pub(crate) const HASH_LOCK: &str = r#"{
        "sof_json": 0,
        "jet_set": { "name": "bitcoin", "hash": "" },
        "body": "4WnVkCHFGq5asQQDAg4VZt0YBAMBs+A4EFTijYwEC0kggA==",
        "body_cmr": "77421dc8592095a0fcba61f7a1fe3a47d3dca614b77c1373f6b016ceb6db185f",
        "params": [
            { "name": "owner", "type": "2^256", "source_type": "Pubkey" },
            { "name": "lock", "type": "2^256" }
        ],
        "witnesses": [
            { "name": "preimage", "type": "2^256" },
            { "name": "sig", "type": "2^512" }
        ],
        "some_later_field": [1, 2, 3]
    }"#;

    #[test]
    fn bytes_round_trip() {
        let object = Object::new();
        let bytes = object.to_bytes();
        assert_eq!(bytes, b"SOF\0\0");
        assert_eq!(Object::from_bytes(&bytes).unwrap(), object);
    }

    #[test]
    fn file_round_trip() {
        let path = std::env::temp_dir().join(format!("sof-round-trip-{}.sof", std::process::id()));
        let object = Object::new();
        object.save(&path).unwrap();
        let loaded = Object::load(&path);
        fs::remove_file(&path).unwrap();
        assert_eq!(loaded.unwrap(), object);
    }

    #[test]
    fn rejects_malformed() {
        assert!(matches!(
            Object::from_bytes(b"psbt\xff"),
            Err(Error::BadMagic(_))
        ));
        assert!(matches!(Object::from_bytes(b"SOF"), Err(Error::Io(_))));
        assert!(matches!(Object::from_bytes(b"SOF\0"), Err(Error::Io(_))));
        assert!(matches!(
            Object::from_bytes(b"SOF\0\x01"),
            Err(Error::UnknownField)
        ));
        assert!(matches!(
            Object::from_bytes(b"SOF\0\0\0"),
            Err(Error::TrailingBytes)
        ));
    }

    #[test]
    fn reads_json() {
        let object = Object::from_json(HASH_LOCK).unwrap();
        assert_eq!(object.jet_set(), "bitcoin");
        assert_eq!(object.body().len(), 34);
        assert_eq!(object.params().len(), 2);
        assert_eq!(object.params()[1].name(), "lock");
        assert_eq!(object.params()[1].ty(), &Final::two_two_n(8).unwrap());
        assert_eq!(object.witnesses()[1].name(), "sig");
        assert_eq!(object.witnesses()[1].ty(), &Final::two_two_n(9).unwrap());
    }

    #[test]
    fn rejects_malformed_json() {
        let with = |from: &str, to: &str| {
            assert!(HASH_LOCK.contains(from));
            Object::from_json(&HASH_LOCK.replace(from, to))
        };
        assert!(matches!(Object::from_json("{}"), Err(Error::Json(_))));
        assert!(matches!(
            with("\"sof_json\": 0", "\"sof_json\": 1"),
            Err(Error::JsonVersion(1))
        ));
        assert!(matches!(with("4WnV", "4W!V"), Err(Error::Base64(_))));
        assert!(matches!(with("77421d", "7742"), Err(Error::BodyCmr(_))));
        assert!(matches!(with("\"lock\"", "\"lo-ck\""), Err(Error::Name(_))));
        assert!(matches!(
            with("\"lock\"", "\"owner\""),
            Err(Error::DuplicateParam(_))
        ));
        assert!(matches!(
            with("\"type\": \"2^512\"", "\"type\": \"2^256*2^256\""),
            Err(Error::Type { .. })
        ));
    }
}

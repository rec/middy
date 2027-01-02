use crate::archive::{Limits, DEFAULT_DESCRIPTOR_LIMIT};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

pub(crate) mod syx;

#[doc = files_doc!(DEFAULT_PAYLOAD_LIMIT)]
pub const DEFAULT_PAYLOAD_LIMIT: usize = 1_048_576;

/// Options for writing a complete file. The descriptor limit applies to middy archives.
#[derive(Clone, Copy, Debug)]
pub struct WriteOptions {
    #[doc = fields_doc!(overwrite)]
    pub overwrite: bool,
    #[doc = fields_doc!(payload_limit)]
    pub payload_limit: usize,
    #[doc = fields_doc!(descriptor_limit)]
    pub descriptor_limit: usize,
}

impl Default for WriteOptions {
    fn default() -> Self {
        Self::from(false)
    }
}

impl From<bool> for WriteOptions {
    fn from(overwrite: bool) -> Self {
        Self {
            overwrite,
            payload_limit: DEFAULT_PAYLOAD_LIMIT,
            descriptor_limit: DEFAULT_DESCRIPTOR_LIMIT,
        }
    }
}

#[doc = files_doc!(write)]
pub fn write(
    records: impl IntoIterator<Item = impl WriteItem>,
    filename: impl AsRef<std::path::Path>,
    options: impl Into<WriteOptions>,
) -> io::Result<()> {
    write_file(
        filename.as_ref(),
        options.into(),
        |error| error,
        |writer| {
            for record in records {
                record.write_item(writer)?;
            }
            Ok(())
        },
    )
}

#[doc = files_doc!(WriteItem)]
pub trait WriteItem {
    #[doc = files_doc!(WriteItem.write_item)]
    fn write_item(self, writer: &mut Writer) -> io::Result<()>;
}

impl<T: WriteRecord> WriteItem for T {
    fn write_item(self, writer: &mut Writer) -> io::Result<()> {
        writer.write(&self)
    }
}

impl<T: WriteRecord> WriteItem for io::Result<T> {
    fn write_item(self, writer: &mut Writer) -> io::Result<()> {
        writer.write(&self?)
    }
}

// The binding shares our file creation flags. Opening a file this way
// bypasses the format checks in Writer::create_with.
#[doc(hidden)]
pub fn open_output(path: impl AsRef<Path>, overwrite: bool) -> io::Result<std::fs::File> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true);
    if overwrite {
        options.create(true).truncate(true);
    } else {
        options.create_new(true);
    }
    options.open(path)
}

// Python needs to propagate iteration errors through the same file
// transaction as write. The callbacks are internal to that transaction.
#[doc(hidden)]
pub fn write_file<E>(
    path: &Path,
    options: WriteOptions,
    map_error: impl Fn(io::Error) -> E,
    fill: impl FnOnce(&mut Writer) -> Result<(), E>,
) -> Result<(), E> {
    let path = std::path::absolute(path).map_err(&map_error)?;
    let extension = path_extension(&path);
    let limits = validate_writer(
        extension,
        Limits {
            payload_limit: options.payload_limit,
            descriptor_limit: options.descriptor_limit,
        },
    )
    .map_err(&map_error)?;
    if !options.overwrite {
        match path.symlink_metadata() {
            Ok(_) => {
                return Err(map_error(io::Error::new(
                    io::ErrorKind::AlreadyExists,
                    format!("destination already exists: {}", path.display()),
                )))
            }
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(map_error(error)),
        }
    }
    let (file, mut pending) = PendingFile::new(&path).map_err(&map_error)?;
    let mut writer = Writer::from_file(file, extension, limits).map_err(&map_error)?;
    fill(&mut writer)?;
    if extension.eq_ignore_ascii_case("syx") && !writer.sysex_written {
        return Err(map_error(invalid(
            0,
            "SYX backup contains no SysEx messages",
        )));
    }
    writer.finish().map_err(&map_error)?;
    drop(writer);
    if options.overwrite {
        std::fs::rename(&pending.0, &path).map_err(&map_error)?;
        pending.0.clear();
    } else {
        pending.publish_new(&path).map_err(&map_error)?;
    }
    Ok(())
}

struct PendingFile(PathBuf);

impl PendingFile {
    fn publish_new(&mut self, target: &Path) -> io::Result<()> {
        #[cfg(unix)]
        fn native_path(path: &Path) -> io::Result<std::ffi::CString> {
            use std::os::unix::ffi::OsStrExt;
            Ok(std::ffi::CString::new(path.as_os_str().as_bytes())?)
        }
        #[cfg(windows)]
        fn native_path(path: &Path) -> io::Result<Vec<u16>> {
            use std::os::windows::ffi::OsStrExt;
            let mut units: Vec<_> = path.as_os_str().encode_wide().collect();
            if units.contains(&0) {
                return Err(io::Error::new(io::ErrorKind::InvalidInput, "null in path"));
            }
            units.push(0);
            Ok(units)
        }
        #[cfg(unix)]
        type Unit = std::ffi::c_char;
        #[cfg(windows)]
        type Unit = u16;
        unsafe extern "C" {
            fn md_publish_new(source: *const Unit, target: *const Unit) -> i32;
        }

        let source = native_path(&self.0)?;
        let destination = native_path(target)?;
        // SAFETY: Both NUL-terminated paths use the platform's native encoding
        // and stay alive until the synchronous rename returns.
        let code = unsafe { md_publish_new(source.as_ptr(), destination.as_ptr()) };
        if code == 0 {
            self.0.clear();
            return Ok(());
        }
        let error = io::Error::from_raw_os_error(code);
        // Some Unix filesystems support links but lack exclusive rename.
        // Link atomically and leave the temporary name for Drop to remove.
        #[cfg(unix)]
        if matches!(
            error.kind(),
            io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
        ) {
            return std::fs::hard_link(&self.0, target);
        }
        Err(error)
    }

    fn new(path: &Path) -> io::Result<(std::fs::File, Self)> {
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        for _ in 0..32 {
            let identity = crate::events::fresh_identity("write")?;
            let path = parent.join(format!(".middy-{:016x}.tmp", {
                use std::hash::{BuildHasher, RandomState};
                RandomState::new().hash_one(identity)
            }));
            match options.open(&path) {
                Ok(file) => return Ok((file, Self(path))),
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => (),
                Err(error) => return Err(error),
            }
        }
        Err(io::Error::new(
            io::ErrorKind::AlreadyExists,
            "could not create a temporary MIDI file",
        ))
    }
}

impl Drop for PendingFile {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

pub(crate) fn invalid(offset: u64, reason: impl std::fmt::Display) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("byte {offset}: {reason}"),
    )
}

#[derive(Debug)]
struct ContextError {
    location: String,
    error: io::Error,
}

impl std::fmt::Display for ContextError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(formatter, "{}: {}", self.location, self.error)
    }
}

impl std::error::Error for ContextError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        Some(&self.error)
    }
}

pub(crate) fn at_location(location: String, error: io::Error) -> io::Error {
    io::Error::new(error.kind(), ContextError { location, error })
}
pub(crate) struct Source<R> {
    pub inner: R,
    pub offset: u64,
    pub limit: usize,
}
impl<R: Read> Source<R> {
    pub fn new(inner: R, limit: usize) -> io::Result<Self> {
        if limit == 0 {
            return Err(invalid(0, "payload limit must be positive"));
        }
        Ok(Self {
            inner,
            offset: 0,
            limit,
        })
    }
    pub fn byte(&mut self) -> io::Result<u8> {
        Ok(self.array::<1>()?[0])
    }
    pub fn optional_byte(&mut self) -> io::Result<Option<u8>> {
        let mut b = [0];
        loop {
            match self.inner.read(&mut b) {
                Ok(0) => return Ok(None),
                Ok(_) => {
                    self.offset += 1;
                    return Ok(Some(b[0]));
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => return Err(at_location(format!("byte {}", self.offset), e)),
            }
        }
    }
    pub fn array<const N: usize>(&mut self) -> io::Result<[u8; N]> {
        let mut b = [0; N];
        self.read_exact(&mut b)?;
        Ok(b)
    }
    pub fn read_exact(&mut self, mut b: &mut [u8]) -> io::Result<()> {
        while !b.is_empty() {
            match self.inner.read(b) {
                Ok(0) => return Err(invalid(self.offset, "truncated input")),
                Ok(n) => {
                    self.offset += n as u64;
                    b = &mut b[n..];
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(at_location(format!("byte {}", self.offset), e)),
            }
        }
        Ok(())
    }
    pub fn payload(&mut self, n: usize) -> io::Result<Vec<u8>> {
        if n > self.limit {
            return Err(invalid(self.offset, "payload exceeds configured limit"));
        }
        let mut b = vec![0; n];
        self.read_exact(&mut b)?;
        Ok(b)
    }
}

/// A lossless file record. MIDI files begin with their header, followed by events.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Record {
    #[doc = files_doc!(Archive)]
    Archive(crate::archive::Record),
    #[doc = files_doc!(Header)]
    Header(crate::smf::Header),
    #[doc = files_doc!(Event)]
    Event(crate::smf::Event),
    #[doc = files_doc!(Clip)]
    Clip(crate::clip::Entry),
}
impl Record {
    #[doc = fields_doc!(channel)]
    pub fn channel(&self) -> Option<u8> {
        use crate::{archive, events::Payload, messages::AnyCommand};
        match self {
            Self::Event(event) => event.channel(),
            Self::Archive(archive::Record::Event(message)) => match message.as_ref() {
                Payload::Message(message) => message.channel(),
                Payload::Ump(message) => {
                    let words = crate::ump::encode(message).ok()?;
                    matches!(words[0] >> 28, 2 | 4).then_some(((words[0] >> 16) as u8 & 15) + 1)
                }
                Payload::Command(command) => match command {
                    AnyCommand::ControlChange(v) => v.channel(),
                    AnyCommand::ParameterSet(v) => v.channel(),
                    AnyCommand::ParameterStep(v) => v.channel(),
                    AnyCommand::ProgramChange(v) => v.channel(),
                    AnyCommand::ZoneConfiguration(v) => Some(v.manager_channel()),
                },
            },
            _ => None,
        }
    }
    #[doc = files_doc!(transpose)]
    pub fn transpose(self, semitones: i64) -> Option<Self> {
        self.transpose_with(semitones, crate::NoteOverflow::Drop)
            .expect("drop cannot fail")
    }

    #[doc = notes_doc!(NoteOverflow)]
    pub fn transpose_with(
        self,
        semitones: i64,
        options: impl Into<crate::TransposeOptions>,
    ) -> Result<Option<Self>, crate::NoteRangeError> {
        use crate::messages::Message;
        Ok(match self {
            Self::Event(event) => event.transpose_with(semitones, options)?.map(Self::Event),
            Self::Archive(crate::archive::Record::Event(message)) => message
                .transpose_with(semitones, options)?
                .map(|m| Self::Archive(crate::archive::Record::Event(Box::new(m)))),
            other => Some(other),
        })
    }
}

type Prefixed<R> = std::io::Chain<std::io::Cursor<Vec<u8>>, R>;
enum Input<R> {
    Archive(crate::archive::Reader<Prefixed<R>>),
    Smf(crate::smf::Reader<Prefixed<R>>),
    Syx(syx::Reader<Prefixed<R>>),
    Clip(crate::clip::Reader<Prefixed<R>>),
}

#[derive(Default)]
pub(crate) struct ReadStatus {
    pub(crate) complete: bool,
    pub(crate) failure: Option<String>,
}

impl ReadStatus {
    pub(crate) fn track<T>(&mut self, next: Option<io::Result<T>>) -> Option<io::Result<T>> {
        match &next {
            Some(Err(error)) => {
                self.complete = false;
                self.failure.get_or_insert_with(|| error.to_string());
            }
            None => self.complete = self.failure.is_none(),
            Some(Ok(_)) => (),
        }
        next
    }
}

#[doc = files_doc!(Reader)]
pub struct Reader<R = std::io::BufReader<std::fs::File>> {
    input: Input<R>,
    header: Option<crate::smf::Header>,
    status: ReadStatus,
    started: bool,
    limit: usize,
}
impl Reader {
    #[doc = fields_doc!(open)]
    pub fn open(path: impl AsRef<std::path::Path>) -> io::Result<Self> {
        Self::new(
            std::io::BufReader::new(std::fs::File::open(path)?),
            DEFAULT_PAYLOAD_LIMIT,
            false,
        )
    }
}
impl<R: Read> Reader<R> {
    #[doc = fields_doc!(Reader.new)]
    pub fn new(
        mut inner: R,
        limits: impl Into<Limits>,
        preserve_unknown: bool,
    ) -> io::Result<Self> {
        let limits = limits.into().validate()?;
        let limit = limits.payload_limit;
        let mut prefix = Vec::new();
        (&mut inner).take(1).read_to_end(&mut prefix)?;
        let syx = prefix.is_empty() || prefix[0] == 240;
        if !syx {
            (&mut inner).take(3).read_to_end(&mut prefix)?;
        }
        let smf = prefix == b"MThd";
        let clip = prefix == b"SMF2";
        let inner = std::io::Cursor::new(prefix).chain(inner);
        let (input, header) = if syx {
            if preserve_unknown {
                return Err(invalid(0, "preserve_unknown does not apply to SysEx files"));
            }
            (Input::Syx(syx::Reader::new(inner, limit)?), None)
        } else if smf {
            if preserve_unknown {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "preserve_unknown does not apply to MIDI files",
                ));
            }
            let reader = crate::smf::Reader::new(inner, limit)?;
            let header = Some(reader.header.clone());
            (Input::Smf(reader), header)
        } else if clip {
            (
                Input::Clip(crate::clip::Reader::new(inner, preserve_unknown)?),
                None,
            )
        } else {
            (
                Input::Archive(crate::archive::Reader::new(
                    inner,
                    limits,
                    preserve_unknown,
                )?),
                None,
            )
        };
        Ok(Self {
            input,
            header,
            status: ReadStatus::default(),
            started: false,
            limit,
        })
    }
    #[doc = files_doc!(Reader.complete)]
    pub fn complete(&self) -> bool {
        self.status.complete
    }
    #[doc = files_doc!(Reader.failure)]
    pub fn failure(&self) -> Option<&str> {
        self.status.failure.as_deref()
    }
}
impl<R: Read> Iterator for Reader<R> {
    type Item = io::Result<Record>;
    fn next(&mut self) -> Option<Self::Item> {
        self.started = true;
        if let Some(header) = self.header.take() {
            return Some(Ok(Record::Header(header)));
        }
        let next = match &mut self.input {
            Input::Archive(reader) => {
                let result = reader.next().map(|v| v.map(Record::Archive));
                self.status.complete = reader.complete;
                self.status.failure = reader.failure.clone();
                return result;
            }
            Input::Smf(reader) => reader.next().map(|v| v.map(Record::Event)),
            Input::Syx(reader) => reader.next().map(|v| {
                v.map(|m| {
                    Record::Archive(crate::archive::Record::Event(Box::new(
                        crate::events::Payload::Message(crate::messages::AnyMessage::SysEx(m)),
                    )))
                })
            }),
            Input::Clip(reader) => reader.next().map(|v| v.map(Record::Clip)),
        };
        self.status.track(next)
    }
}

#[doc = files_doc!(MergedEvents)]
pub struct MergedEvents<R> {
    reader: crate::smf::MergedReader<R>,
    status: ReadStatus,
}
impl<R: Read + Seek> MergedEvents<R> {
    #[doc = files_doc!(MergedEvents.header)]
    pub fn header(&self) -> &crate::smf::Header {
        &self.reader.header
    }
    #[doc = files_doc!(MergedEvents.complete)]
    pub fn complete(&self) -> bool {
        self.status.complete
    }
    #[doc = files_doc!(MergedEvents.failure)]
    pub fn failure(&self) -> Option<&str> {
        self.status.failure.as_deref()
    }
}
impl<R: Read + Seek> Iterator for MergedEvents<R> {
    type Item = io::Result<crate::smf::Event>;
    fn next(&mut self) -> Option<Self::Item> {
        self.status.track(self.reader.next())
    }
}

enum TimedInput<R> {
    Smf(crate::file_timing::SmfReader<R>),
    Clip(crate::clip::TimedMessages<Prefixed<R>>),
}
#[doc = files_doc!(TimedMessages)]
pub struct TimedMessages<R> {
    input: TimedInput<R>,
    status: ReadStatus,
}
impl<R: Read + Seek> TimedMessages<R> {
    #[doc = files_doc!(TimedMessages.header)]
    pub fn header(&self) -> Option<&crate::smf::Header> {
        match &self.input {
            TimedInput::Smf(reader) => Some(reader.header()),
            TimedInput::Clip(_) => None,
        }
    }
    #[doc = files_doc!(TimedMessages.clock)]
    pub fn clock(&self) -> &crate::events::Clock {
        match &self.input {
            TimedInput::Smf(reader) => reader.clock(),
            TimedInput::Clip(reader) => reader.clock(),
        }
    }
    #[doc = files_doc!(TimedMessages.origin)]
    pub fn origin(&self) -> crate::events::Timestamp {
        match &self.input {
            TimedInput::Smf(reader) => reader.origin(),
            TimedInput::Clip(reader) => reader.origin(),
        }
    }
    #[doc = files_doc!(TimedMessages.complete)]
    pub fn complete(&self) -> bool {
        self.status.complete
    }
    #[doc = files_doc!(TimedMessages.failure)]
    pub fn failure(&self) -> Option<&str> {
        self.status.failure.as_deref()
    }
}
impl<R: Read + Seek> Iterator for TimedMessages<R> {
    type Item = io::Result<crate::live::Item>;
    fn next(&mut self) -> Option<Self::Item> {
        self.status.track(match &mut self.input {
            TimedInput::Smf(reader) => reader.next(),
            TimedInput::Clip(reader) => reader.next(),
        })
    }
}

impl<R: Read + Seek> Reader<R> {
    // Python must check options before taking ownership of the reader.
    // Rust callers get these checks when they select a reading mode.
    #[doc(hidden)]
    pub fn validate_view(
        &self,
        stream: Option<&str>,
        sequence: Option<u16>,
        track_limit: usize,
        buffer_limit: usize,
        include_configuration: bool,
    ) -> io::Result<()> {
        if self.started {
            return Err(invalid(0, "select a reading mode before iteration starts"));
        }
        if stream == Some("") {
            return Err(invalid(0, "empty source"));
        }
        match &self.input {
            Input::Smf(reader) => {
                if include_configuration {
                    return Err(invalid(
                        0,
                        "include_configuration applies only to Clip files",
                    ));
                }
                reader
                    .header
                    .validate_merge(sequence, track_limit, buffer_limit)
            }
            _ if stream.is_none() => Err(invalid(0, "merged requires a Standard MIDI File")),
            Input::Clip(_) => {
                if sequence.is_some() {
                    return Err(invalid(0, "sequence applies only to Standard MIDI Files"));
                }
                if track_limit != 128 || buffer_limit != 8_388_608 {
                    return Err(invalid(0, "merge limits apply only to Standard MIDI Files"));
                }
                Ok(())
            }
            _ => Err(invalid(
                0,
                "timed requires a Standard MIDI File or MIDI Clip",
            )),
        }
    }

    #[doc = files_doc!(Reader.merged)]
    pub fn merged(
        self,
        sequence: Option<u16>,
        track_limit: usize,
        buffer_limit: usize,
    ) -> io::Result<MergedEvents<R>> {
        if self.started {
            return Err(invalid(0, "select a reading mode before iteration starts"));
        }
        let Input::Smf(reader) = self.input else {
            return Err(invalid(0, "merged requires a Standard MIDI File"));
        };
        let source = reader.into_source();
        let (_, mut inner) = source.inner.into_inner();
        let rewind = i64::try_from(source.offset)
            .map_err(|_| invalid(0, "MIDI header exceeds seek range"))?;
        inner.seek(SeekFrom::Current(-rewind))?;
        Ok(MergedEvents {
            reader: crate::smf::MergedReader::new(
                inner,
                self.limit,
                track_limit,
                buffer_limit,
                sequence,
            )?,
            status: ReadStatus::default(),
        })
    }

    #[doc = files_doc!(Reader.timed)]
    pub fn timed(
        self,
        stream: String,
        sequence: Option<u16>,
        track_limit: usize,
        buffer_limit: usize,
        include_configuration: bool,
    ) -> io::Result<TimedMessages<R>> {
        self.validate_view(
            Some(&stream),
            sequence,
            track_limit,
            buffer_limit,
            include_configuration,
        )?;
        let input = match self.input {
            Input::Smf(_) => {
                let limit = self.limit;
                let merged = self.merged(sequence, track_limit, buffer_limit)?;
                TimedInput::Smf(crate::file_timing::SmfReader::new(
                    merged.reader,
                    stream,
                    sequence,
                    limit,
                )?)
            }
            Input::Clip(reader) => TimedInput::Clip(reader.timed(stream, include_configuration)?),
            _ => {
                return Err(invalid(
                    0,
                    "timed requires a Standard MIDI File or MIDI Clip",
                ))
            }
        };
        Ok(TimedMessages {
            input,
            status: ReadStatus::default(),
        })
    }
}

enum Output<W> {
    Clip(crate::clip::Writer<W>),
    Archive(crate::archive::Writer<W>),
    AwaitingHeader(W),
    Smf(crate::smf::Writer<W>),
    AwaitingFileHeader(std::io::BufWriter<std::fs::File>),
    SmfFile(crate::smf::Writer<std::io::BufWriter<std::fs::File>>),
    Syx(W),
}
#[doc = files_doc!(Writer)]
pub struct Writer<W = std::fs::File> {
    output: Option<Output<W>>,
    limit: usize,
    sysex_written: bool,
}
impl Writer {
    #[doc = files_doc!(create)]
    pub fn create(path: impl AsRef<std::path::Path>) -> io::Result<Self> {
        Self::create_with(path, WriteOptions::default())
    }

    /// Open a streaming destination. Overwrite replaces existing contents immediately.
    pub fn create_with(
        path: impl AsRef<Path>,
        options: impl Into<WriteOptions>,
    ) -> io::Result<Self> {
        let path = path.as_ref();
        let extension = path_extension(path);
        let options = options.into();
        let limits = validate_writer(
            extension,
            Limits {
                payload_limit: options.payload_limit,
                descriptor_limit: options.descriptor_limit,
            },
        )?;
        Self::from_file(open_output(path, options.overwrite)?, extension, limits)
    }

    fn from_file(file: std::fs::File, extension: &str, limits: Limits) -> io::Result<Self> {
        let mut writer = Self::new(file, extension, limits)?;
        if let Some(Output::AwaitingHeader(file)) = writer.output {
            writer.output = Some(Output::AwaitingFileHeader(std::io::BufWriter::new(file)));
        }
        Ok(writer)
    }
}
fn path_extension(path: &Path) -> &str {
    path.extension().and_then(|v| v.to_str()).unwrap_or("")
}
// Python checks the format and limits before opening the destination.
#[doc(hidden)]
pub fn validate_writer(extension: &str, limits: Limits) -> io::Result<Limits> {
    match extension.to_ascii_lowercase().as_str() {
        "middy" => {
            limits.trailer_reason_limit()?;
        }
        "mid" | "midi" => {
            if limits.payload_limit < crate::smf::HEADER_BYTES {
                return Err(invalid(0, "invalid payload limit/header size"));
            }
        }
        "syx" | "clip" | "midi2" => (),
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "expected .mid, .midi, .clip, .midi2, .syx or .middy destination",
            ));
        }
    }
    limits.validate()
}
impl<W: Write + std::io::Seek> Writer<W> {
    /// For streams, specify the same extension used by a filename destination.
    pub fn new(inner: W, extension: &str, limits: impl Into<Limits>) -> io::Result<Self> {
        let limits = validate_writer(extension, limits.into())?;
        let output = if extension.eq_ignore_ascii_case("middy") {
            Output::Archive(crate::archive::Writer::new(inner, limits)?)
        } else if extension.eq_ignore_ascii_case("clip") || extension.eq_ignore_ascii_case("midi2")
        {
            Output::Clip(crate::clip::Writer::new(inner)?)
        } else if extension.eq_ignore_ascii_case("syx") {
            Output::Syx(inner)
        } else {
            Output::AwaitingHeader(inner)
        };
        Ok(Self {
            output: Some(output),
            limit: limits.payload_limit,
            sysex_written: false,
        })
    }
    #[doc = files_doc!(Writer.write)]
    pub fn write(&mut self, record: &(impl WriteRecord + ?Sized)) -> io::Result<()> {
        record.write_to(self)
    }
    fn write_record(&mut self, record: &Record) -> io::Result<()> {
        match (self.output.as_mut(), record) {
            (Some(Output::Clip(writer)), Record::Clip(entry)) => writer.write_entry(entry),
            (
                Some(Output::Syx(writer)),
                Record::Archive(crate::archive::Record::Event(message)),
            ) => {
                use crate::events::Payload;
                use crate::messages::AnyMessage;
                use crate::ump::PacketValue;

                match message.as_ref() {
                    Payload::Message(AnyMessage::SysEx(message)) => {
                        syx::validate(message, self.limit)?;
                        if let Err(error) = syx::write(writer, message) {
                            self.output = None;
                            return Err(error);
                        }
                        self.sysex_written = true;
                    }
                    Payload::Ump(packet)
                        if match packet {
                            PacketValue::SysEx7(_) | PacketValue::SysEx8(_) => true,
                            PacketValue::Opaque(packet) => {
                                let [header, status, ..] = packet.words()[0].to_be_bytes();
                                matches!((header >> 4, status >> 4), (3 | 5, 0..=3))
                            }
                            _ => false,
                        } =>
                    {
                        return Err(invalid(
                            0,
                            "SYX cannot represent UMP SysEx7 or SysEx8 packets. Explicitly convert compatible data to MIDI 1 SysEx messages before writing.",
                        ));
                    }
                    _ => {}
                }
                Ok(())
            }
            (
                Some(Output::Syx(_)),
                Record::Archive(
                    crate::archive::Record::Clock(_)
                    | crate::archive::Record::Stream { .. }
                    | crate::archive::Record::Metadata { .. },
                ),
            ) => Ok(()),
            (
                Some(Output::Syx(_)),
                Record::Archive(
                    crate::archive::Record::Gap { .. }
                    | crate::archive::Record::Discontinuity { .. },
                ),
            ) => Err(invalid(0, "SYX cannot preserve a gap or discontinuity")),
            (Some(Output::Archive(writer)), Record::Archive(record)) => writer.write(record),
            (Some(Output::Smf(writer)), Record::Event(event)) => writer.write(event),
            (Some(Output::SmfFile(writer)), Record::Event(event)) => writer.write(event),
            (Some(Output::AwaitingFileHeader(_)), Record::Header(header)) => {
                let Some(Output::AwaitingFileHeader(inner)) = self.output.take() else {
                    unreachable!()
                };
                self.output = Some(Output::SmfFile(crate::smf::Writer::new(
                    inner,
                    header.clone(),
                    self.limit,
                )?));
                Ok(())
            }
            (Some(Output::AwaitingHeader(_)), Record::Header(header)) => {
                let Some(Output::AwaitingHeader(inner)) = self.output.take() else {
                    unreachable!()
                };
                self.output = Some(Output::Smf(crate::smf::Writer::new(
                    inner,
                    header.clone(),
                    self.limit,
                )?));
                Ok(())
            }
            (None, _) => Err(invalid(0, "writer closed or failed")),
            _ => Err(invalid(
                0,
                "record does not match destination format or MIDI header order",
            )),
        }
    }
    #[doc = files_doc!(Writer.finish)]
    pub fn finish(&mut self) -> io::Result<()> {
        self.finish_with(true, "")
    }
    #[doc = files_doc!(finish_with)]
    pub fn finish_with(&mut self, complete: bool, reason: &str) -> io::Result<()> {
        match self.output.as_mut() {
            Some(Output::Clip(writer)) => {
                if !complete || !reason.is_empty() {
                    return Err(invalid(0, "completion status applies only to archives"));
                }
                writer.finish()?;
            }
            Some(Output::Archive(writer)) => writer.finish(complete, reason)?,
            Some(Output::SmfFile(writer)) => {
                if !complete || !reason.is_empty() {
                    return Err(invalid(0, "completion status applies only to archives"));
                }
                writer.finish()?;
            }
            Some(Output::Smf(writer)) => {
                if !complete || !reason.is_empty() {
                    return Err(invalid(0, "completion status applies only to archives"));
                }
                writer.finish()?;
            }
            Some(Output::Syx(writer)) => {
                if !complete || !reason.is_empty() {
                    return Err(invalid(0, "completion status applies only to archives"));
                }
                let result = writer.flush();
                self.output = None;
                return result;
            }
            Some(Output::AwaitingHeader(_) | Output::AwaitingFileHeader(_)) => {
                return Err(invalid(0, "MIDI header must be written first"))
            }
            None => return Err(invalid(0, "writer closed or failed")),
        }
        self.output = None;
        Ok(())
    }
}

/// Values accepted by the generic writer: file records and primitive messages.
pub trait WriteRecord {
    #[doc = files_doc!(write_to)]
    fn write_to<W: Write + std::io::Seek>(&self, writer: &mut Writer<W>) -> io::Result<()>;
}
impl WriteRecord for Record {
    fn write_to<W: Write + std::io::Seek>(&self, writer: &mut Writer<W>) -> io::Result<()> {
        writer.write_record(self)
    }
}
impl WriteRecord for crate::archive::Record {
    fn write_to<W: Write + std::io::Seek>(&self, writer: &mut Writer<W>) -> io::Result<()> {
        writer.write_record(&Record::Archive(self.clone()))
    }
}

macro_rules! file_records {
    ($($kind:ident: $record:ty),* $(,)?) => {$(
        impl WriteRecord for $record {
            fn write_to<W: Write + Seek>(&self, writer: &mut Writer<W>) -> io::Result<()> {
                writer.write_record(&Record::$kind(self.clone()))
            }
        }
    )*};
}

file_records! {
    Header: crate::smf::Header,
    Event: crate::smf::Event,
    Clip: crate::clip::Entry,
}

impl<T: Clone + Into<crate::events::Payload>> WriteRecord for T {
    fn write_to<W: Write + std::io::Seek>(&self, writer: &mut Writer<W>) -> io::Result<()> {
        writer.write_record(&Record::Archive(crate::archive::Record::Event(Box::new(
            self.clone().into(),
        ))))
    }
}

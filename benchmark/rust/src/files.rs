use std::fs::{self, File, OpenOptions};
use std::hint::black_box;
use std::io::{self, BufReader, Write};
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use middy::files::DEFAULT_PAYLOAD_LIMIT;
use middy::smf::{Event, Header, Reader, Writer};

use crate::Report;

pub fn measure(
    input: &Path,
    repetitions: usize,
    report: &mut Report<impl Write>,
) -> io::Result<()> {
    const SEMITONES: i64 = 12;
    let (header, expected) = read_all(input)?;
    assert_eq!(
        (header.format(), header.tracks(), header.division()),
        (1, 4, 480)
    );
    let mut dimensions = vec![
        ("records", expected.len() as u64),
        ("tracks", header.tracks().into()),
        ("input_bytes", fs::metadata(input)?.len()),
    ];
    let mut reads = Vec::with_capacity(repetitions);
    let mut writes = Vec::with_capacity(repetitions);
    let mut path_writes = Vec::with_capacity(repetitions);
    let mut transforms = Vec::with_capacity(repetitions);
    for _ in 0..repetitions {
        let start = Instant::now();
        let result = black_box(read_all(input)?);
        reads.push(start.elapsed().as_secs_f64() * 1000.0);
        assert_eq!(result.0, header);
        assert_eq!(result.1, expected);
        drop(result);

        let start = Instant::now();
        let (output, file) = OutputFile::new(input)?;
        let mut writer = Writer::new(file, header.clone(), DEFAULT_PAYLOAD_LIMIT)?;
        for event in &expected {
            writer.write(event)?;
        }
        writer.finish()?;
        writes.push(start.elapsed().as_secs_f64() * 1000.0);
        drop(writer);
        let (output_header, events) = read_all(&output.0)?;
        assert_eq!(output_header, header);
        assert_eq!(events, expected);
        drop(events);
        drop(output);

        // Keep the original raw File measurement as a control. The path API
        // owns the destination and can therefore choose its own buffering.
        let start = Instant::now();
        let path = OutputFile::path(input)?;
        let mut writer = middy::files::Writer::create(&path)?;
        let output = OutputFile(path);
        writer.write(&header)?;
        for event in &expected {
            writer.write(event)?;
        }
        writer.finish()?;
        path_writes.push(start.elapsed().as_secs_f64() * 1000.0);
        drop(writer);
        let (output_header, events) = read_all(&output.0)?;
        assert_eq!(output_header, header);
        assert_eq!(events, expected);
        drop(events);
        drop(output);

        let start = Instant::now();
        let reader = reader(input)?;
        let (output, file) = OutputFile::new(input)?;
        let mut writer = Writer::new(file, reader.header.clone(), DEFAULT_PAYLOAD_LIMIT)?;
        for event in reader {
            writer.write(
                &event?
                    .transpose(SEMITONES)
                    .ok_or_else(|| io::Error::other("note outside MIDI range"))?,
            )?;
        }
        writer.finish()?;
        transforms.push(start.elapsed().as_secs_f64() * 1000.0);
        drop(writer);
        let (output_header, events) = read_all(&output.0)?;
        assert_eq!(output_header, header);
        assert_eq!(events.len(), expected.len());
        for (actual, original) in events.iter().zip(&expected) {
            assert_eq!(Some(actual), original.clone().transpose(SEMITONES).as_ref());
        }
    }
    report.row("smf_read", "ms/file", &reads, &dimensions)?;
    report.row("smf_write", "ms/file", &writes, &dimensions)?;
    report.row("smf_write_path", "ms/file", &path_writes, &dimensions)?;
    dimensions.push(("transpose_semitones", SEMITONES as u64));
    report.row(
        "smf_read_transpose_write",
        "ms/file",
        &transforms,
        &dimensions,
    )
}

fn reader(path: &Path) -> io::Result<Reader<BufReader<File>>> {
    Reader::new(BufReader::new(File::open(path)?), DEFAULT_PAYLOAD_LIMIT)
}

fn read_all(path: &Path) -> io::Result<(Header, Vec<Event>)> {
    let reader = reader(path)?;
    Ok((reader.header.clone(), reader.collect::<io::Result<_>>()?))
}

struct OutputFile(PathBuf);

impl OutputFile {
    fn path(input: &Path) -> io::Result<PathBuf> {
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(io::Error::other)?
            .as_nanos();
        Ok(input.with_file_name(format!(
            "middy-rust-bench-{}-{time}.mid",
            std::process::id()
        )))
    }

    fn new(input: &Path) -> io::Result<(Self, File)> {
        let path = Self::path(input)?;
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)?;
        Ok((Self(path), file))
    }
}

impl Drop for OutputFile {
    fn drop(&mut self) {
        if let Err(error) = fs::remove_file(&self.0) {
            eprintln!("could not remove {}: {error}", self.0.display());
        }
    }
}

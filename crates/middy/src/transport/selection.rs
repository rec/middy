//! Shared name and wildcard selection for MIDI discovery.

use super::Port;
use std::io;

pub(crate) fn select_port<'a>(ports: &'a [Port], pattern: Option<&str>) -> io::Result<&'a Port> {
    Ok(&ports[select_port_index(ports.iter().map(|p| p.name()), pattern)?])
}
#[doc = midi_doc!(select_port_index)]
pub fn select_port_index<'a>(
    names: impl IntoIterator<Item = &'a str>,
    pattern: Option<&str>,
) -> io::Result<usize> {
    let mut names = names.into_iter().enumerate();
    let Some(pattern) = pattern else {
        return names
            .next()
            .map(|(i, _)| i)
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no MIDI ports available"));
    };
    if pattern.is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "port pattern must not be empty",
        ));
    }
    let mut matches = names.filter(|(_, n)| port_matches(pattern, n));
    let (index, _) = matches
        .next()
        .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, "no matching MIDI port"))?;
    if matches.next().is_some() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "port pattern matches multiple ports",
        ));
    }
    Ok(index)
}
pub(crate) fn port_matches(pattern: &str, name: &str) -> bool {
    let Some((prefix, rest)) = pattern.split_once('*') else {
        return name == pattern;
    };
    let Some(mut remaining) = name.strip_prefix(prefix) else {
        return false;
    };
    let mut parts = rest.split('*').peekable();
    while let Some(part) = parts.next() {
        if parts.peek().is_none() {
            return remaining.ends_with(part);
        }
        let Some((_, tail)) = remaining.split_once(part) else {
            return false;
        };
        remaining = tail;
    }
    true
}

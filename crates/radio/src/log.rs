use std::{
    fmt::Write as _,
    fs::{self, File},
    io::{self, Read as _, Seek, SeekFrom, Write},
    os::{
        fd::AsFd,
        unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    },
    path::Path,
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};

/// The maximum regular log file size before the daemon truncates it.
pub const LOG_MAX_BYTES: u64 = 1 << 20;
/// A quoted text value, unsigned number or boolean in a log line.
pub enum Field<'a> {
    Text(&'a str),
    Number(u64),
    Bool(bool),
}

/// Formats whole seconds since the Unix epoch as a UTC timestamp.
pub fn utc(secs: u64) -> String {
    // Civil date from days since the epoch, in 400-year Gregorian eras.
    let days = (secs / 86400) as i64 + 719468;
    let era = days / 146097;
    let day_of_era = days % 146097;
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36524 - day_of_era / 146096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_from_march = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_from_march + 2) / 5 + 1;
    let month = month_from_march + if month_from_march < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    let time = secs % 86400;
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}Z",
        time / 3600,
        time / 60 % 60,
        time % 60
    )
}

/// Formats one timestamped event with escaped fields and a trailing newline.
pub fn line(secs: u64, source: &str, event: &str, fields: &[(&str, Field)]) -> String {
    let mut text = format!("{} {source} {event}", utc(secs));
    for (key, value) in fields {
        match value {
            Field::Text(value) => {
                let _ = write!(text, " {key}={value:?}");
            }
            Field::Bool(value) => {
                let _ = write!(text, " {key}={value}");
            }
            Field::Number(value) => {
                let _ = write!(text, " {key}={value}");
            }
        }
    }
    text.push('\n');
    text
}

/// Appends one event to an existing regular file, ignoring every error.
pub fn append(path: &Path, source: &str, event: &str, fields: &[(&str, Field)]) {
    let Ok(mut file) = File::options()
        .append(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
    else {
        return;
    };
    if !file.metadata().is_ok_and(|meta| meta.is_file()) {
        return;
    }
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |time| time.as_secs());
    let _ = file.write_all(line(secs, source, event, fields).as_bytes());
}

/// A shared event log with a cap on regular file size.
#[derive(Clone)]
pub struct Log {
    file: Option<Arc<Mutex<File>>>,
    cap: u64,
}

impl Log {
    /// Returns a log that discards every event.
    pub fn none() -> Self {
        Self {
            file: None,
            cap: LOG_MAX_BYTES,
        }
    }

    /// Opens a private regular log, sharing the daemon's capped writer.
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = File::options()
            .append(true)
            .create(true)
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
            .open(path)?;
        if !file.metadata()?.is_file() {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
        Ok(Self::to_file(file, LOG_MAX_BYTES))
    }

    /// Returns a log writing to standard error when it can be cloned.
    pub fn stderr(log: &Path) -> Self {
        io::stderr()
            .as_fd()
            .try_clone_to_owned()
            .map(|fd| Self::stderr_file(File::from(fd), log))
            .unwrap_or_else(|_| Self::none())
    }

    pub(crate) fn stderr_file(file: File, log: &Path) -> Self {
        let same_file = file
            .metadata()
            .ok()
            .zip(fs::metadata(log).ok())
            .is_some_and(|(fd, path)| {
                fd.is_file() && fd.dev() == path.dev() && fd.ino() == path.ino()
            });
        Self::to_file(file, if same_file { LOG_MAX_BYTES } else { u64::MAX })
    }

    /// Returns a log writing to the supplied file with the given size cap.
    pub fn to_file(file: File, cap: u64) -> Self {
        Self {
            file: Some(Arc::new(Mutex::new(file))),
            cap,
        }
    }

    /// Writes one event, truncating a regular file at its cap and ignoring errors.
    pub fn event(&self, source: &str, event: &str, fields: &[(&str, Field)]) {
        let Some(file) = &self.file else {
            return;
        };
        let secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |time| time.as_secs());
        let mut file = file.lock().unwrap_or_else(|poison| poison.into_inner());
        if file
            .metadata()
            .is_ok_and(|meta| meta.is_file() && meta.len() >= self.cap)
            && file.set_len(0).is_ok()
        {
            let _ = file.seek(SeekFrom::Start(0));
            let _ = file.write_all(
                line(
                    secs,
                    "log",
                    "truncated",
                    &[("limit", Field::Number(self.cap))],
                )
                .as_bytes(),
            );
        }
        let _ = file.write_all(line(secs, source, event, fields).as_bytes());
    }
}

/// The refusal for a log page limit outside 1 to 200.
pub const PAGE_LIMIT: &str = "limit must be 1 to 200";
/// The refusal for a log that is missing, linked, not a regular file or not this user's.
pub const UNREADABLE: &str = "the log could not be read";
/// The longest returned log line in bytes, before its `…`.
const PAGE_LINE_BYTES: usize = 1024;
/// The most bytes one page reads: a capped log plus slack for the line written past the cap.
const PAGE_WINDOW: u64 = LOG_MAX_BYTES + (64 << 10);

/// Reads whole lines of this user's log after a byte cursor, oldest first.
///
/// With no `after`, it answers the last `limit` whole lines. A cursor past the end means the log
/// was emptied since, so the page starts at 0 with `reset`. A cursor inside a line starts at the
/// next whole line. A last line with no newline yet is never returned.
pub fn read_page(
    path: Option<&Path>,
    own_uid: u32,
    after: Option<u64>,
    limit: Option<u32>,
) -> Result<radio_client::LogPage, String> {
    let limit = match limit {
        None => 100,
        Some(limit @ 1..=200) => limit as usize,
        Some(_) => return Err(PAGE_LIMIT.into()),
    };
    let path = path.ok_or_else(|| UNREADABLE.to_string())?;
    let mut file = File::options()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)
        .map_err(|_| UNREADABLE.to_string())?;
    let meta = file.metadata().map_err(|_| UNREADABLE.to_string())?;
    if !meta.is_file() || meta.uid() != own_uid {
        return Err(UNREADABLE.into());
    }
    let len = meta.len();
    let reset = after.is_some_and(|after| after > len);
    // A tail starts a window back from the end; a cursor reads from one byte before itself, so
    // it can tell a line boundary from the middle of a line.
    let begin = match after {
        None => len.saturating_sub(PAGE_WINDOW),
        Some(_) if reset => 0,
        Some(after) => after.saturating_sub(1),
    };
    let window = PAGE_WINDOW.min(len - begin);
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(begin))
        .and_then(|_| io::Read::take(&mut file, window).read_to_end(&mut bytes))
        .map_err(|_| UNREADABLE.to_string())?;
    let mid_line = match after {
        None => begin > 0,
        Some(after) => !reset && after > 0 && bytes.first() != Some(&b'\n'),
    };
    let first = if mid_line {
        match bytes.iter().position(|b| *b == b'\n') {
            Some(at) => at + 1,
            // A line longer than the window is skipped; an unfinished one is waited for.
            None if begin + window < len => bytes.len(),
            None => {
                return Ok(radio_client::LogPage {
                    lines: Vec::new(),
                    cursor: after.unwrap_or(begin),
                    more: false,
                    reset,
                });
            }
        }
    } else if after.is_some_and(|after| !reset && after > 0) {
        1
    } else {
        0
    };
    let mut ends = Vec::new();
    let mut at = first;
    while let Some(next) = bytes[at.min(bytes.len())..]
        .iter()
        .position(|b| *b == b'\n')
    {
        ends.push((at, at + next));
        at += next + 1;
    }
    let (chosen, more) = if after.is_none() {
        (&ends[ends.len().saturating_sub(limit)..], false)
    } else {
        (&ends[..ends.len().min(limit)], ends.len() > limit)
    };
    let cursor = begin
        + chosen
            .last()
            .map_or(first.min(bytes.len()), |(_, end)| end + 1) as u64;
    let lines = chosen
        .iter()
        .map(|(start, end)| cut_line(String::from_utf8_lossy(&bytes[*start..*end]).into_owned()))
        .collect();
    Ok(radio_client::LogPage {
        lines,
        cursor,
        more,
        reset,
    })
}

fn cut_line(mut line: String) -> String {
    if line.len() > PAGE_LINE_BYTES {
        let mut at = PAGE_LINE_BYTES;
        while !line.is_char_boundary(at) {
            at -= 1;
        }
        line.truncate(at);
        line.push('…');
    }
    line
}

#[cfg(test)]
#[path = "log_tests.rs"]
mod tests;

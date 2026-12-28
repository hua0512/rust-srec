//! Joins the XML chat files of a recording's parts into one that fits the
//! joined video.
//!
//! Unlike reading the files into a [`Pool`](crate::Pool) and writing that, this
//! only moves the messages in time. Everything else about them is copied as it
//! is, including attributes this crate knows nothing about, so that no gift
//! price or sender is lost.

use std::borrow::Cow;
use std::fs::File;
use std::io::{BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use quick_xml::events::attributes::Attribute;
use quick_xml::events::{BytesEnd, BytesStart, Event};
use quick_xml::{Reader, Writer};

use crate::error::{Error, Result};
use crate::model::InputFormat;
use crate::parser::number::parse_f64_prefix;
use crate::parser::xml::{ElementKind, extract_io_error, strip_utf8_bom};

/// Position of the message number in the `p` attribute of `<d>`.
const ROW_FIELD: usize = 7;

/// The chat file of one part, and where that part lies in the joined video.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct JoinPart {
    pub path: PathBuf,
    /// Where the part starts.
    pub start: Duration,
    /// Where the next part starts. A message sent after the part's video ended
    /// is placed here, rather than over the pictures of the next part. `None`
    /// for the last part.
    pub end: Option<Duration>,
}

/// What [`join_xml_files`] wrote.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct JoinReport {
    /// Messages in the joined file, gifts and other paid ones included.
    pub messages: u64,
    /// Files with content that could not be read, such as one cut off by a
    /// crash. The joined file has their other messages.
    pub incomplete: Vec<PathBuf>,
}

/// Joins the chat files of `parts`, in this order, into a new file at `output`.
///
/// The header and everything else that is no message comes from the first file.
/// Fails if none of the files has a root element.
pub fn join_xml_files(parts: &[JoinPart], output: &Path) -> Result<JoinReport> {
    let file = File::create(output)
        .map_err(|source| Error::io_path("creating joined chat", output, source))?;
    let mut joiner = Joiner::new(BufWriter::new(file));
    let mut report = JoinReport::default();
    for part in parts {
        let file = File::open(&part.path)
            .map_err(|source| Error::io_path("opening chat", &part.path, source))?;
        if !joiner.append(BufReader::new(file), part)? {
            report.incomplete.push(part.path.clone());
        }
    }
    report.messages = joiner.messages;
    joiner.finish()?;
    Ok(report)
}

struct Joiner<W: Write> {
    out: Writer<W>,
    /// Name of the root element, once it is written.
    root: Option<String>,
    messages: u64,
}

impl<W: Write> Joiner<W> {
    fn new(out: W) -> Self {
        Self {
            out: Writer::new(out),
            root: None,
            messages: 0,
        }
    }

    /// Copies one file and returns whether all of it could be read.
    fn append(&mut self, mut input: impl BufRead, part: &JoinPart) -> Result<bool> {
        strip_utf8_bom(&mut input, u64::MAX)?;
        let is_first = self.root.is_none();
        let mut xml = Reader::from_reader(input);
        let mut buf = Vec::with_capacity(4096);
        let mut comments = Vec::new();
        // An element is only written once it is complete.
        let mut element = Writer::new(Vec::with_capacity(512));
        let mut copying = false;
        let mut depth = 0_usize;
        let mut complete = true;

        loop {
            buf.clear();
            let event = match xml.read_event_into(&mut buf) {
                Ok(event) => event,
                Err(error) => match extract_io_error(&error, u64::MAX) {
                    Some(error) => return Err(error),
                    None => return Ok(false),
                },
            };
            match event {
                Event::Eof => return Ok(false),
                Event::Comment(comment) if depth == 0 && is_first => {
                    comments.push(comment.into_owned());
                }
                Event::Start(root) if depth == 0 => {
                    if is_first {
                        self.open(&comments, root)?;
                    }
                    depth = 1;
                }
                Event::Empty(root) if depth == 0 => {
                    if is_first {
                        self.open(&comments, root)?;
                    }
                    return Ok(complete);
                }
                _ if depth == 0 => {}
                Event::End(_) if depth == 1 => return Ok(complete),
                ref event @ (Event::Start(ref start) | Event::Empty(ref start)) if depth == 1 => {
                    let is_message = ElementKind::from_tag(start.name().as_ref()).is_some();
                    let start = if is_message {
                        let placed = place(start, part, self.messages + 1);
                        complete &= placed.is_some();
                        placed
                    } else {
                        is_first.then(|| start.borrow())
                    };
                    let is_empty = matches!(event, Event::Empty(_));
                    copying = start.is_some();
                    if let Some(start) = start {
                        element.get_mut().clear();
                        element.write_event(if is_empty {
                            Event::Empty(start)
                        } else {
                            Event::Start(start)
                        })?;
                        self.messages += u64::from(is_message && is_empty);
                    }
                    if !is_empty {
                        depth = 2;
                    } else if copying {
                        self.write_element(element.get_ref())?;
                    }
                }
                _ if depth == 1 => {}
                event => {
                    match &event {
                        Event::Start(_) => depth += 1,
                        Event::End(_) => depth -= 1,
                        _ => {}
                    }
                    if !copying {
                        continue;
                    }
                    let ended = match &event {
                        Event::End(end) if depth == 1 => {
                            Some(ElementKind::from_tag(end.name().as_ref()).is_some())
                        }
                        _ => None,
                    };
                    element.write_event(event)?;
                    if let Some(is_message) = ended {
                        self.messages += u64::from(is_message);
                        self.write_element(element.get_ref())?;
                    }
                }
            }
        }
    }

    fn open(
        &mut self,
        comments: &[quick_xml::events::BytesText<'_>],
        root: BytesStart<'_>,
    ) -> Result<()> {
        let out = self.out.get_mut();
        out.write_all(b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n")?;
        for comment in comments {
            self.out.write_event(Event::Comment(comment.borrow()))?;
            self.out.get_mut().write_all(b"\n")?;
        }
        self.root = Some(root.name().as_ref().to_owned());
        self.out.write_event(Event::Start(root))?;
        self.out.get_mut().write_all(b"\n")?;
        Ok(())
    }

    fn write_element(&mut self, element: &[u8]) -> Result<()> {
        let out = self.out.get_mut();
        out.write_all(b"  ")?;
        out.write_all(element)?;
        out.write_all(b"\n")?;
        Ok(())
    }

    fn finish(mut self) -> Result<()> {
        let Some(root) = self.root.take() else {
            return Err(Error::Parse {
                format: InputFormat::Xml,
                detail: "none of the chat files has a root element".to_owned(),
            });
        };
        self.out.write_event(Event::End(BytesEnd::new(root)))?;
        let out = self.out.get_mut();
        out.write_all(b"\n")?;
        out.flush()?;
        Ok(())
    }
}

/// The start tag of a message with its time in the joined video, or `None` if
/// the tag has no readable time.
fn place<'a>(message: &BytesStart<'a>, part: &JoinPart, row: u64) -> Option<BytesStart<'static>> {
    let name = message.name();
    let is_chat = name.as_ref() == "d";
    let time_key = if is_chat { "p" } else { "ts" };
    let mut placed = BytesStart::new(name.as_ref().to_owned());
    let mut found = false;
    let mut attributes = message.attributes();
    attributes.with_checks(false);
    for attribute in attributes {
        let Attribute { key, value } = attribute.ok()?;
        // Values are written in double quotes, whichever they had.
        let value = if value.contains('"') {
            Cow::Owned(value.replace('"', "&quot;"))
        } else {
            value
        };
        let value = if key.as_ref() != time_key {
            value
        } else {
            found = true;
            let time = joined_time(&value, part)?;
            Cow::Owned(if is_chat {
                let mut fields: Vec<Cow<'_, str>> = value.split(',').map(Cow::Borrowed).collect();
                fields[0] = Cow::Owned(time);
                // Players may take two messages of one number for the same.
                if let Some(field) = fields.get_mut(ROW_FIELD) {
                    *field = Cow::Owned(row.to_string());
                }
                fields.join(",")
            } else {
                time
            })
        };
        placed.push_attribute(Attribute { key, value });
    }
    found.then_some(placed)
}

/// The time that `value` starts with, moved to the joined video.
fn joined_time(value: &str, part: &JoinPart) -> Option<String> {
    let (seconds, _) = parse_f64_prefix(value)?;
    let millis = |time: Duration| u64::try_from(time.as_millis()).unwrap_or(u64::MAX);
    // The cast saturates, and turns a negative time into 0.
    let mut time = millis(part.start).saturating_add((seconds * 1000.0).round() as u64);
    if let Some(end) = part.end {
        time = time.min(millis(end));
    }
    Some(format!("{}.{:03}", time / 1000, time % 1000))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn part(dir: &Path, name: &str, xml: &str, start: u64, end: Option<u64>) -> JoinPart {
        let path = dir.join(name);
        std::fs::write(&path, xml).unwrap();
        JoinPart {
            path,
            start: Duration::from_millis(start),
            end: end.map(Duration::from_millis),
        }
    }

    #[test]
    fn messages_move_in_time_and_keep_everything_else() {
        let dir = tempfile::tempdir().unwrap();
        let first = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- Rust-Srec version: 0.9.3 -->
<i>
  <chatserver>chat.bilibili.com</chatserver>
  <d p="1.500,1,25,16777215,1700000001500,0,1a2b,1" user="A &amp; B">1 &lt; 2 &#x1F600;</d>
  <gift ts="9.000" giftname="Rose" giftcount="3" price="100" user="C" uid="7" timestamp="1700000009000" coins="1" coin="diamond"></gift>
</i>
"#;
        let second = r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- second header -->
<i>
  <chatserver>other</chatserver>
  <sc ts="0.250" user="D" uid="8" price="30" time="60" timestamp="1700000010250">hi</sc>
  <guard ts="1.000" user='say "x"' uid="9" level="3" count="1" giftname="舰长" price="138000" timestamp="1700000011000" future="kept"></guard>
  <gift ts="1.250" giftname="Star"/>
  <d p="2.000,5,25,255,1700000012000,0,ff,4" user="E"><![CDATA[a<b]]></d>
</i>
"#;
        // The gift came after the first part's video had ended.
        let parts = [
            part(dir.path(), "0.xml", first, 0, Some(8_000)),
            part(dir.path(), "1.xml", second, 3_608_000, None),
        ];
        let output = dir.path().join("joined.xml");
        let report = join_xml_files(&parts, &output).unwrap();
        assert_eq!(
            report,
            JoinReport {
                messages: 6,
                incomplete: Vec::new()
            }
        );
        assert_eq!(
            std::fs::read_to_string(&output).unwrap(),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!-- Rust-Srec version: 0.9.3 -->
<i>
  <chatserver>chat.bilibili.com</chatserver>
  <d p="1.500,1,25,16777215,1700000001500,0,1a2b,1" user="A &amp; B">1 &lt; 2 &#x1F600;</d>
  <gift ts="8.000" giftname="Rose" giftcount="3" price="100" user="C" uid="7" timestamp="1700000009000" coins="1" coin="diamond"></gift>
  <sc ts="3608.250" user="D" uid="8" price="30" time="60" timestamp="1700000010250">hi</sc>
  <guard ts="3609.000" user="say &quot;x&quot;" uid="9" level="3" count="1" giftname="舰长" price="138000" timestamp="1700000011000" future="kept"></guard>
  <gift ts="3609.250" giftname="Star"/>
  <d p="3610.000,5,25,255,1700000012000,0,ff,6" user="E"><![CDATA[a<b]]></d>
</i>
"#
        );
    }

    #[test]
    fn damaged_files_give_what_can_be_read_and_are_reported() {
        let dir = tempfile::tempdir().unwrap();
        let empty = part(dir.path(), "empty.xml", "", 0, Some(1_000));
        let cut_off = part(
            dir.path(),
            "cut.xml",
            "<i>\n<d p=\"0.5,1\">whole</d>\n<d p=\"0.7,1\">ha",
            1_000,
            Some(2_000),
        );
        let no_time = part(
            dir.path(),
            "time.xml",
            "<i><gift giftname=\"x\"/><d p=\"soon,1\">x</d><d p=\"1,1\">timed</d></i>",
            2_000,
            None,
        );
        let output = dir.path().join("joined.xml");
        let parts = [empty.clone(), cut_off, no_time];
        let report = join_xml_files(&parts, &output).unwrap();
        assert_eq!(report.messages, 2);
        assert_eq!(report.incomplete, parts.map(|part| part.path));
        let joined = std::fs::read_to_string(&output).unwrap();
        assert!(
            joined.ends_with(
                "<i>\n  <d p=\"1.500,1\">whole</d>\n  <d p=\"3.000,1\">timed</d>\n</i>\n"
            ),
            "{joined}"
        );

        assert!(join_xml_files(&[empty], &output).is_err());
    }
}

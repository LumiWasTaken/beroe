use std::fmt;

use beroe_models::{SubtitleCue, SubtitleTrackData};

use crate::http::{encode_path_segment, HttpError, HttpResult, JellyfinHttpClient};

pub const DEFAULT_MAX_SUBTITLE_BYTES: usize = 2 * 1024 * 1024;

pub type SubtitleResult<T> = Result<T, SubtitleError>;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SubtitleError {
    EmptyUrl,
    PayloadTooLarge { url: String, limit_bytes: usize },
    Http(HttpError),
}

impl fmt::Display for SubtitleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::EmptyUrl => write!(f, "empty subtitle url"),
            Self::PayloadTooLarge { url, limit_bytes } => {
                write!(f, "subtitle payload from {url} exceeds {limit_bytes} bytes")
            }
            Self::Http(err) => write!(f, "{err}"),
        }
    }
}

impl std::error::Error for SubtitleError {}

impl From<HttpError> for SubtitleError {
    fn from(value: HttpError) -> Self {
        Self::Http(value)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SubtitleFormat {
    #[default]
    Srt,
    Vtt,
}

impl SubtitleFormat {
    #[inline]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Srt => "srt",
            Self::Vtt => "vtt",
        }
    }

    #[inline]
    pub const fn stream_extension(self) -> &'static str {
        self.as_str()
    }

    pub fn from_hint(hint: &str) -> Option<Self> {
        let base = hint.trim().split(['?', '#']).next().unwrap_or("");
        let token = base.rsplit_once('.').map_or(base, |(_, ext)| ext);
        if token.eq_ignore_ascii_case("vtt") || token.eq_ignore_ascii_case("webvtt") {
            Some(Self::Vtt)
        } else if token.eq_ignore_ascii_case("srt") || token.eq_ignore_ascii_case("subrip") {
            Some(Self::Srt)
        } else {
            None
        }
    }

    pub fn detect(raw: &str) -> Self {
        let trimmed = strip_utf8_bom(raw).trim_start_matches([' ', '\t', '\r', '\n']);
        if is_webvtt_signature(trimmed) {
            Self::Vtt
        } else {
            Self::Srt
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CueTextAlign {
    Start,
    #[default]
    Center,
    End,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CueSettings {
    pub align: CueTextAlign,
    pub line_percent: Option<u8>,
    pub position_percent: Option<u8>,
    pub size_percent: Option<u8>,
    pub ass_alignment: Option<u8>,
}

impl CueSettings {
    pub fn parse(raw: &str) -> Self {
        let mut out = Self::default();
        for token in raw.split_ascii_whitespace() {
            let Some((key, val)) = token.split_once(':') else {
                continue;
            };
            let primary = val.split(',').next().unwrap_or(val);
            if key.eq_ignore_ascii_case("align") {
                if primary.eq_ignore_ascii_case("start") || primary.eq_ignore_ascii_case("left") {
                    out.align = CueTextAlign::Start;
                } else if primary.eq_ignore_ascii_case("end")
                    || primary.eq_ignore_ascii_case("right")
                {
                    out.align = CueTextAlign::End;
                } else if primary.eq_ignore_ascii_case("center")
                    || primary.eq_ignore_ascii_case("middle")
                {
                    out.align = CueTextAlign::Center;
                }
            } else if key.eq_ignore_ascii_case("line") {
                out.line_percent = parse_percent_u8(primary);
            } else if key.eq_ignore_ascii_case("position") {
                out.position_percent = parse_percent_u8(primary);
            } else if key.eq_ignore_ascii_case("size") {
                out.size_percent = parse_percent_u8(primary);
            }
        }
        out
    }

    /// True for ASS `{\an7..9}` or WebVTT `line <= 30%`.
    #[inline]
    pub const fn is_top_aligned(&self) -> bool {
        matches!(self.ass_alignment, Some(7..=9))
            || matches!(self.line_percent, Some(pct) if pct <= 30)
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubtitleTrackCues {
    format: SubtitleFormat,
    cues: Vec<SubtitleCue>,
    settings: Vec<CueSettings>,
    prefix_max_end_ms: Vec<u64>,
}

impl SubtitleTrackCues {
    pub fn new(format: SubtitleFormat, cues: Vec<SubtitleCue>) -> Self {
        let entries = cues
            .into_iter()
            .filter(|cue| cue.end_ms > cue.start_ms && !cue.text.trim().is_empty())
            .map(|cue| (cue, CueSettings::default()))
            .collect();
        Self::from_entries(format, entries)
    }

    pub fn parse(raw: &str) -> Self {
        Self::parse_with_format(raw, SubtitleFormat::detect(raw))
    }

    pub fn parse_bytes(bytes: &[u8], format_hint: Option<&str>) -> Self {
        let text = decode_subtitle_bytes(bytes);
        let detected = SubtitleFormat::detect(&text);
        let format = if detected == SubtitleFormat::Vtt {
            SubtitleFormat::Vtt
        } else {
            format_hint
                .and_then(SubtitleFormat::from_hint)
                .unwrap_or(detected)
        };
        Self::parse_with_format(&text, format)
    }

    pub fn parse_with_format(raw: &str, format: SubtitleFormat) -> Self {
        let clean = strip_utf8_bom(raw);
        let is_vtt = format == SubtitleFormat::Vtt || is_webvtt_signature(clean.trim_start());
        let resolved_format = if is_vtt {
            SubtitleFormat::Vtt
        } else {
            SubtitleFormat::Srt
        };

        let mut lines = LineIter { rest: clean }.peekable();
        let mut entries: Vec<(SubtitleCue, CueSettings)> = Vec::new();
        let mut saw_first = false;

        while let Some(line) = lines.peek().copied() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                lines.next();
                continue;
            }

            if !saw_first {
                saw_first = true;
                if is_vtt && is_webvtt_signature(trimmed) {
                    lines.next();
                    while let Some(hdr) = lines.peek().copied() {
                        if hdr.trim().is_empty() || parse_timing_line(hdr).is_some() {
                            break;
                        }
                        lines.next();
                    }
                    continue;
                }
            }

            if is_vtt && is_vtt_metadata_block(trimmed) {
                lines.next();
                for blk_line in lines.by_ref() {
                    if blk_line.trim().is_empty() {
                        break;
                    }
                }
                continue;
            }

            let timing = if let Some(t) = parse_timing_line(trimmed) {
                lines.next();
                Some(t)
            } else {
                let candidate = lines.next().unwrap_or("");
                if candidate.contains("-->") {
                    skip_until_cue_boundary(&mut lines);
                    continue;
                }
                lines.peek().copied().and_then(|next| {
                    let t = parse_timing_line(next.trim())?;
                    lines.next();
                    Some(t)
                })
            };

            let Some((start_ms, end_ms, mut settings)) = timing else {
                continue;
            };

            let mut payload = String::new();
            while let Some(cue_line) = lines.peek().copied() {
                let ct = cue_line.trim();
                if ct.is_empty()
                    || parse_timing_line(ct).is_some()
                    || (is_ascii_digits(ct) && peek_second_is_timing(&lines))
                {
                    break;
                }
                lines.next();
                if !payload.is_empty() {
                    payload.push('\n');
                }
                payload.push_str(cue_line);
            }

            if end_ms <= start_ms {
                continue;
            }
            let (text, ass_align) = sanitize_cue_text_with_meta(&payload);
            if text.is_empty() {
                continue;
            }

            if let Some(an) = ass_align {
                settings.ass_alignment = Some(an);
                if settings.align == CueTextAlign::Center {
                    settings.align = match an {
                        1 | 4 | 7 => CueTextAlign::Start,
                        3 | 6 | 9 => CueTextAlign::End,
                        _ => CueTextAlign::Center,
                    };
                }
            }

            let order = entries.len();
            entries.push((
                SubtitleCue {
                    index: order,
                    start_ms,
                    end_ms,
                    text,
                },
                settings,
            ));
        }

        Self::from_entries(resolved_format, entries)
    }

    pub fn from_srt(raw: &str) -> Self {
        Self::parse_with_format(raw, SubtitleFormat::Srt)
    }

    pub fn from_vtt(raw: &str) -> Self {
        Self::parse_with_format(raw, SubtitleFormat::Vtt)
    }

    #[inline]
    pub const fn format(&self) -> SubtitleFormat {
        self.format
    }

    #[inline]
    pub fn cues(&self) -> &[SubtitleCue] {
        &self.cues
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.cues.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.cues.is_empty()
    }

    #[inline]
    pub fn cue_settings(&self, index: usize) -> Option<&CueSettings> {
        self.settings.get(index)
    }

    pub fn active_at(&self, position_ms: u64) -> Vec<&SubtitleCue> {
        let upper = self
            .cues
            .partition_point(|cue| cue.start_ms <= position_ms)
            .min(self.prefix_max_end_ms.len());
        let mut active = Vec::new();
        for (cue, &max_end) in self.cues[..upper]
            .iter()
            .zip(&self.prefix_max_end_ms[..upper])
            .rev()
        {
            if max_end <= position_ms {
                break;
            }
            if cue.end_ms > position_ms {
                active.push(cue);
            }
        }
        active.reverse();
        active
    }

    pub fn active_at_offset(&self, position_ms: u64, offset_ms: i64) -> Vec<&SubtitleCue> {
        let effective_signed = i128::from(position_ms) - i128::from(offset_ms);
        let Ok(effective_ms) = u64::try_from(effective_signed) else {
            return Vec::new();
        };
        self.active_at(effective_ms)
    }

    pub fn into_track_data(self, stream_index: u32, language: Option<String>) -> SubtitleTrackData {
        SubtitleTrackData::new(stream_index, language, self.format.as_str(), self.cues)
    }

    pub fn to_track_data(&self, stream_index: u32, language: Option<String>) -> SubtitleTrackData {
        SubtitleTrackData::new(
            stream_index,
            language,
            self.format.as_str(),
            self.cues.clone(),
        )
    }

    fn from_entries(format: SubtitleFormat, mut entries: Vec<(SubtitleCue, CueSettings)>) -> Self {
        entries.sort_by(|(a, _), (b, _)| {
            a.start_ms
                .cmp(&b.start_ms)
                .then_with(|| a.index.cmp(&b.index))
                .then_with(|| a.end_ms.cmp(&b.end_ms))
        });

        let mut cues = Vec::with_capacity(entries.len());
        let mut settings = Vec::with_capacity(entries.len());
        let mut prefix_max_end_ms = Vec::with_capacity(entries.len());
        let mut running_max = 0_u64;

        for (idx, (mut cue, setting)) in entries.into_iter().enumerate() {
            cue.index = idx;
            running_max = running_max.max(cue.end_ms);
            cues.push(cue);
            settings.push(setting);
            prefix_max_end_ms.push(running_max);
        }

        Self {
            format,
            cues,
            settings,
            prefix_max_end_ms,
        }
    }
}

pub fn external_subtitle_stream_path(
    item_id: &str,
    media_source_id: &str,
    stream_index: u32,
    format: SubtitleFormat,
) -> HttpResult<String> {
    let encoded_item = encode_path_segment(item_id)?;
    let encoded_source = encode_path_segment(media_source_id)?;
    Ok(format!(
        "/Videos/{encoded_item}/{encoded_source}/Subtitles/{stream_index}/Stream.{}",
        format.stream_extension()
    ))
}

pub fn fetch_subtitle_cues(
    client: &JellyfinHttpClient,
    url_or_path: &str,
    format_hint: Option<&str>,
) -> SubtitleResult<SubtitleTrackCues> {
    let trimmed = url_or_path.trim();
    if trimmed.is_empty() {
        return Err(SubtitleError::EmptyUrl);
    }
    let bytes = match client.get_bytes_bounded(trimmed, DEFAULT_MAX_SUBTITLE_BYTES) {
        Ok(b) => b,
        Err(HttpError::ResponseTooLarge { url, limit_bytes }) => {
            return Err(SubtitleError::PayloadTooLarge { url, limit_bytes });
        }
        Err(err) => return Err(SubtitleError::Http(err)),
    };
    Ok(SubtitleTrackCues::parse_bytes(
        &bytes,
        format_hint.or(Some(trimmed)),
    ))
}

pub fn fetch_subtitle_track_data(
    client: &JellyfinHttpClient,
    stream_index: u32,
    language: Option<String>,
    url_or_path: &str,
    format_hint: Option<&str>,
) -> SubtitleResult<SubtitleTrackData> {
    Ok(fetch_subtitle_cues(client, url_or_path, format_hint)?
        .into_track_data(stream_index, language))
}

#[inline]
pub fn parse_subtitles(raw: &str) -> SubtitleTrackCues {
    SubtitleTrackCues::parse(raw)
}

#[inline]
pub fn parse_srt(raw: &str) -> SubtitleTrackCues {
    SubtitleTrackCues::from_srt(raw)
}

#[inline]
pub fn parse_vtt(raw: &str) -> SubtitleTrackCues {
    SubtitleTrackCues::from_vtt(raw)
}

pub fn decode_subtitle_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        return decode_utf16_pairs(rest, u16::from_le_bytes);
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        return decode_utf16_pairs(rest, u16::from_be_bytes);
    }
    String::from_utf8_lossy(bytes).into_owned()
}

fn decode_utf16_pairs(bytes: &[u8], to_u16: fn([u8; 2]) -> u16) -> String {
    let units = bytes.chunks_exact(2).map(|p| to_u16([p[0], p[1]]));
    char::decode_utf16(units)
        .map(|r| r.unwrap_or(char::REPLACEMENT_CHARACTER))
        .collect()
}

pub fn parse_timestamp_ms(raw: &str) -> Option<u64> {
    let s = raw.trim();
    if s.is_empty() {
        return None;
    }
    let (hms, frac_ms, has_frac) = if let Some((l, r)) = s.split_once([',', '.']) {
        (l, parse_millis_fraction(r)?, true)
    } else {
        (s, 0_u64, false)
    };

    let mut parts = hms.split(':');
    let (first, second, third) = (parts.next()?, parts.next()?, parts.next());
    if parts.next().is_some() {
        return None;
    }
    let (hours, mins, secs) = match third {
        Some(sec_s) => (parse_u64(first)?, parse_u64(second)?, parse_u64(sec_s)?),
        None if has_frac => (0_u64, parse_u64(first)?, parse_u64(second)?),
        None => return None,
    };
    if mins >= 60 || secs >= 60 {
        return None;
    }
    hours
        .checked_mul(3_600)?
        .checked_add(mins * 60 + secs)?
        .checked_mul(1_000)?
        .checked_add(frac_ms)
}

pub fn sanitize_cue_text(raw: &str) -> String {
    sanitize_cue_text_with_meta(raw).0
}

fn skip_until_cue_boundary(lines: &mut std::iter::Peekable<LineIter<'_>>) {
    while let Some(line) = lines.peek().copied() {
        let ct = line.trim();
        if ct.is_empty()
            || parse_timing_line(ct).is_some()
            || (is_ascii_digits(ct) && peek_second_is_timing(lines))
        {
            break;
        }
        lines.next();
    }
}

fn peek_second_is_timing(lines: &std::iter::Peekable<LineIter<'_>>) -> bool {
    let mut clone = lines.clone();
    let _ = clone.next();
    clone
        .next()
        .is_some_and(|s| parse_timing_line(s.trim()).is_some())
}

fn parse_timing_line(line: &str) -> Option<(u64, u64, CueSettings)> {
    let (lhs, rhs) = line.split_once("-->")?;
    let start_tok = lhs.trim();
    if start_tok.is_empty() || start_tok.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    let start_ms = parse_timestamp_ms(start_tok)?;
    let rhs_trim = rhs.trim_start();
    if rhs_trim.is_empty() {
        return None;
    }
    let (end_tok, cfg_raw) = match rhs_trim.find(|c: char| c.is_ascii_whitespace()) {
        Some(pos) => (&rhs_trim[..pos], &rhs_trim[pos..]),
        None => (rhs_trim, ""),
    };
    Some((
        start_ms,
        parse_timestamp_ms(end_tok)?,
        CueSettings::parse(cfg_raw),
    ))
}

fn sanitize_cue_text_with_meta(raw: &str) -> (String, Option<u8>) {
    let mut out = String::with_capacity(raw.len());
    let mut ass_alignment = None;
    let mut chars = raw.chars();

    while let Some(ch) = chars.next() {
        match ch {
            '<' => {
                if let Some((after, is_br)) = try_consume_angle_tag(&chars) {
                    chars = after;
                    if is_br {
                        out.push('\n');
                    }
                } else {
                    out.push('<');
                }
            }
            '{' => {
                if let Some((after, an)) = try_consume_brace_override(&chars) {
                    chars = after;
                    if ass_alignment.is_none() {
                        ass_alignment = an;
                    }
                } else {
                    out.push('{');
                }
            }
            '&' => {
                if let Some((after, decoded)) = try_consume_html_entity(&chars) {
                    chars = after;
                    out.push_str(&decoded);
                } else {
                    out.push('&');
                }
            }
            _ => out.push(ch),
        }
    }

    let mut lines: Vec<&str> = out
        .split('\n')
        .map(|l| l.trim_matches([' ', '\t', '\r']))
        .collect();
    while lines.last().is_some_and(|l| l.is_empty()) {
        lines.pop();
    }
    let start = lines
        .iter()
        .position(|l| !l.is_empty())
        .unwrap_or(lines.len());
    (lines[start..].join("\n"), ass_alignment)
}

fn try_consume_angle_tag<'a>(chars: &std::str::Chars<'a>) -> Option<(std::str::Chars<'a>, bool)> {
    let mut look = chars.clone();
    let rest = look.as_str();
    if let Some(after_c) = rest.strip_prefix("!--") {
        let end = after_c.find("-->")?;
        return Some((after_c[end + 3..].chars(), false));
    }
    let first = look.next()?;
    let close = rest.find('>')?;
    let body = &rest[..close];
    if body.contains('\n') {
        return None;
    }
    let valid = if first == '/' {
        look.next().is_some_and(|c| c.is_ascii_alphabetic())
    } else {
        first.is_ascii_alphabetic() || (first.is_ascii_digit() && body.contains(':'))
    };
    if !valid {
        return None;
    }
    let is_br = body.trim_end_matches('/').trim().eq_ignore_ascii_case("br");
    Some((rest[close + 1..].chars(), is_br))
}

fn try_consume_brace_override<'a>(
    chars: &std::str::Chars<'a>,
) -> Option<(std::str::Chars<'a>, Option<u8>)> {
    let rest = chars.as_str();
    if !(rest.starts_with('\\') || rest.starts_with("y:") || rest.starts_with("Y:")) {
        return None;
    }
    let close = rest.find('}')?;
    let body = &rest[..close];
    if body.contains('\n') {
        return None;
    }
    let found_an = body.split('\\').skip(1).find_map(|part| {
        let d = part.strip_prefix("an")?.bytes().next()?;
        (b'1'..=b'9').contains(&d).then_some(d - b'0')
    });
    Some((rest[close + 1..].chars(), found_an))
}

fn try_consume_html_entity<'a>(
    chars: &std::str::Chars<'a>,
) -> Option<(std::str::Chars<'a>, String)> {
    let rest = chars.as_str();
    let semi = rest
        .char_indices()
        .take(14)
        .find_map(|(i, c)| (c == ';').then_some(i))?;
    if semi == 0 {
        return None;
    }
    let entity = &rest[..semi];
    let after = rest[semi + 1..].chars();
    if let Some(hex) = entity
        .strip_prefix("#x")
        .or_else(|| entity.strip_prefix("#X"))
    {
        if hex.is_empty() || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        return Some((
            after,
            char::from_u32(u32::from_str_radix(hex, 16).ok()?)?.to_string(),
        ));
    }
    if let Some(dec) = entity.strip_prefix('#') {
        let code = parse_u64(dec).and_then(|v| u32::try_from(v).ok())?;
        return Some((after, char::from_u32(code)?.to_string()));
    }
    let named = match entity {
        "amp" | "AMP" => "&",
        "lt" | "LT" => "<",
        "gt" | "GT" => ">",
        "quot" | "QUOT" => "\"",
        "apos" => "'",
        "nbsp" => " ",
        "lrm" | "rlm" => "",
        _ => return None,
    };
    Some((after, named.to_string()))
}

#[inline]
fn strip_utf8_bom(raw: &str) -> &str {
    raw.trim_start_matches('\u{FEFF}')
}

#[inline]
fn is_webvtt_signature(s: &str) -> bool {
    s.strip_prefix("WEBVTT")
        .is_some_and(|rest| rest.is_empty() || rest.starts_with([' ', '\t', '\r', '\n']))
}

#[inline]
fn is_vtt_metadata_block(trimmed_line: &str) -> bool {
    ["NOTE", "STYLE", "REGION"].iter().any(|kw| {
        trimmed_line
            .strip_prefix(kw)
            .is_some_and(|r| r.is_empty() || r.starts_with([' ', '\t']))
    })
}

#[inline]
fn is_ascii_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

#[inline]
fn parse_u64(s: &str) -> Option<u64> {
    is_ascii_digits(s).then(|| s.parse::<u64>().ok()).flatten()
}

fn parse_millis_fraction(s: &str) -> Option<u64> {
    if !is_ascii_digits(s) {
        return None;
    }
    let b = s.as_bytes();
    Some(match b.len() {
        1 => u64::from(b[0] - b'0') * 100,
        2 => (u64::from(b[0] - b'0') * 10 + u64::from(b[1] - b'0')) * 10,
        _ => u64::from(b[0] - b'0') * 100 + u64::from(b[1] - b'0') * 10 + u64::from(b[2] - b'0'),
    })
}

fn parse_percent_u8(s: &str) -> Option<u8> {
    let v = s.strip_suffix('%').and_then(parse_u64)?;
    (v <= 100).then_some(v as u8)
}

#[derive(Clone)]
struct LineIter<'a> {
    rest: &'a str,
}

impl<'a> Iterator for LineIter<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<Self::Item> {
        if self.rest.is_empty() {
            return None;
        }
        for (idx, &b) in self.rest.as_bytes().iter().enumerate() {
            if b == b'\n' || b == b'\r' {
                let line = &self.rest[..idx];
                let skip = if b == b'\r' && self.rest.as_bytes().get(idx + 1) == Some(&b'\n') {
                    2
                } else {
                    1
                };
                self.rest = &self.rest[idx + skip..];
                return Some(line);
            }
        }
        Some(std::mem::take(&mut self.rest))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_srt_multiline_html_and_ass_tags() {
        let srt = concat!(
            "1\r\n00:00:01,250 --> 00:00:04,500\r\n",
            "{\\an8}{\\pos(960,80)}<i>Previously on</i> <font color=\"#ff0\">Starflight</font>\r\n",
            "Second line &amp; &#9834;<br/>Third line\r\n\r\n",
            "2\r\n00:01:05.05 --> 00:01:08.9\r\nMath check: x < 5 &lt;3\r\n",
        );
        let track = SubtitleTrackCues::parse(srt);
        assert_eq!((track.format(), track.len()), (SubtitleFormat::Srt, 2));
        assert_eq!(
            (track.cues()[0].start_ms, track.cues()[0].end_ms),
            (1_250, 4_500)
        );
        assert_eq!(
            track.cues()[0].text,
            "Previously on Starflight\nSecond line & \u{266a}\nThird line"
        );
        assert!(track
            .cue_settings(0)
            .is_some_and(CueSettings::is_top_aligned));
        assert_eq!(
            (track.cues()[1].start_ms, track.cues()[1].end_ms),
            (65_050, 68_900)
        );
        assert_eq!(track.cues()[1].text, "Math check: x < 5 <3");
    }

    #[test]
    fn parses_webvtt_short_timestamps_settings_and_skips_metadata() {
        let vtt = concat!(
            "\u{FEFF}WEBVTT - Episode Captions\nX-TIMESTAMP-MAP=LOCAL:00:00:00.000,MPEGTS:900000\n\n",
            "STYLE\n::cue { color: yellow; }\n\n",
            "NOTE\n00:00:01.000 --> 00:00:02.000 commented out cue\n\n",
            "REGION\nid:top width:80%\n\n",
            "intro-1\n00:02.500 --> 00:06.750 line:20% position:50% size:80% align:end\n",
            "<v Captain><c.yellow>Engage</c> <00:03.200>drive!</v>\n",
        );
        let track = SubtitleTrackCues::parse(vtt);
        assert_eq!((track.format(), track.len()), (SubtitleFormat::Vtt, 1));
        assert_eq!(
            (track.cues()[0].start_ms, track.cues()[0].end_ms),
            (2_500, 6_750)
        );
        assert_eq!(track.cues()[0].text, "Engage drive!");
        let cfg = track.cue_settings(0).expect("vtt cue settings");
        assert_eq!(
            (
                cfg.align,
                cfg.line_percent,
                cfg.position_percent,
                cfg.size_percent
            ),
            (CueTextAlign::End, Some(20), Some(50), Some(80))
        );
    }

    #[test]
    fn handles_utf8_and_utf16_boms_and_bare_cr_newlines() {
        let track =
            SubtitleTrackCues::parse("\u{FEFF}1\r00:00:01,000 --> 00:00:02,000\rHello BOM\r\r");
        assert_eq!(track.len(), 1);
        assert_eq!(track.cues()[0].text, "Hello BOM");

        let mut utf16le = vec![0xFF, 0xFE];
        for unit in "WEBVTT\n\n00:01.000 --> 00:03.000\nUTF16 Cue\n".encode_utf16() {
            utf16le.extend_from_slice(&unit.to_le_bytes());
        }
        let vtt = SubtitleTrackCues::parse_bytes(&utf16le, None);
        assert_eq!((vtt.format(), vtt.len()), (SubtitleFormat::Vtt, 1));
        assert_eq!(vtt.cues()[0].text, "UTF16 Cue");
    }

    #[test]
    fn tolerates_malformed_lines_overflows_and_empty_tag_cues() {
        let messy = concat!(
            "random header garbage\nnot-a-timestamp --> 00:00:02,000\norphaned bad text\n\n",
            "99999999999999999999:00:00,000 --> 99999999999999999999:00:05,000\noverflow\n\n",
            "00:00:99,000 --> 00:00:05,000\ninvalid seconds\n\n",
            "00:00:08,000 --> 00:00:04,000\ninverted timestamps\n\n",
            "00:00:10,000 --> 00:00:12,000\n{\\an8}<i>   </i>\n\n",
            "1\n00:00:15,000-->00:00:18,000\nRecovered 1\n",
            "2\n00:00:19,000 --> 00:00:21,000\nRecovered without blank line\n",
        );
        let track = SubtitleTrackCues::parse(messy);
        assert_eq!(track.len(), 2);
        assert_eq!(
            (track.cues()[0].start_ms, track.cues()[0].text.as_str()),
            (15_000, "Recovered 1")
        );
        assert_eq!(track.cues()[1].start_ms, 19_000);
    }

    #[test]
    fn active_at_resolves_overlapping_and_unsorted_cues_via_binary_search() {
        let raw = concat!(
            "1\n00:00:02,500 --> 00:00:04,000\nDialogue B\n\n",
            "2\n00:00:01,000 --> 00:00:10,000\nTop Banner Sign\n\n",
            "3\n00:00:02,000 --> 00:00:03,000\nDialogue A\n",
        );
        let track = SubtitleTrackCues::parse(raw);
        assert_eq!(track.len(), 3);
        assert!(track.active_at(999).is_empty());

        let texts = |ms| -> Vec<&str> {
            track
                .active_at(ms)
                .into_iter()
                .map(|c| c.text.as_str())
                .collect()
        };
        assert_eq!(
            texts(2_700),
            vec!["Top Banner Sign", "Dialogue A", "Dialogue B"]
        );
        assert_eq!(texts(3_000), vec!["Top Banner Sign", "Dialogue B"]);
        assert_eq!(texts(7_500), vec!["Top Banner Sign"]);

        assert!(track.active_at(10_000).is_empty());
        assert_eq!(track.active_at_offset(800, -250).len(), 1);
        assert!(track.active_at_offset(500, 1_000).is_empty());
        assert_eq!(
            external_subtitle_stream_path("item-1", "src-1", 4, SubtitleFormat::Srt),
            Ok("/Videos/item-1/src-1/Subtitles/4/Stream.srt".to_string())
        );
        assert_eq!(
            external_subtitle_stream_path("ep [01] #2?a", "src 東京", 2, SubtitleFormat::Vtt),
            Ok(
                "/Videos/ep%20%5B01%5D%20%232%3Fa/src%20%E6%9D%B1%E4%BA%AC/Subtitles/2/Stream.vtt"
                    .to_string()
            )
        );
        for (item, src) in [("", "src-1"), ("..", "src-1"), ("item-1", ".")] {
            assert!(external_subtitle_stream_path(item, src, 0, SubtitleFormat::Srt).is_err());
        }

        let track_data = track.into_track_data(4, Some("eng".to_string()));
        assert_eq!(
            (track_data.stream_index, track_data.format.as_str()),
            (4, "srt")
        );
        assert_eq!(track_data.active_cues_at(2_700, 0).len(), 3);
    }
}

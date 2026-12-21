//! Zeit- und Formatierungs-Hilfen (Port von TimeUtil / FormatUtil des Originals).

/// Formatiert Millisekunden wie das Original: `[h:]mm:ss`, `None` = Livestream.
pub fn format_time(ms: Option<u64>) -> String {
    let Some(ms) = ms else { return "LIVE".into() };
    let mut seconds = ((ms as f64) / 1000.0).round() as u64;
    let hours = seconds / 3600;
    seconds %= 3600;
    let minutes = seconds / 60;
    seconds %= 60;
    if hours > 0 {
        format!("{hours}:{minutes:02}:{seconds:02}")
    } else {
        format!("{minutes:02}:{seconds:02}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SeekTime {
    pub milliseconds: i64,
    pub relative: bool,
}

/// Parst Seek-Angaben: `[+|-] HH:MM:SS | MM:SS | SS` oder `[+|-] 1h2m3s`.
pub fn parse_time(args: &str) -> Option<SeekTime> {
    let args = args.trim();
    if args.is_empty() {
        return None;
    }
    let mut timestamp = args;
    let mut relative = false;
    let mut backwards = false;
    let first = timestamp.chars().next()?;
    if first == '+' || first == '-' {
        relative = true;
        backwards = first == '-';
        timestamp = &timestamp[1..];
    }
    let mut ms = parse_colon_time(timestamp);
    if ms == -1 {
        ms = parse_unit_time(timestamp);
    }
    if ms == -1 {
        return None;
    }
    if backwards {
        ms = -ms;
    }
    Some(SeekTime { milliseconds: ms, relative })
}

fn parse_colon_time(timestamp: &str) -> i64 {
    let mut parts: Vec<&str> = timestamp.split(':').filter(|_| true).collect();
    // Java's split(":+") fasst mehrere ':' zusammen und entfernt leere Teile am Ende
    let mut merged: Vec<&str> = Vec::new();
    for (i, p) in parts.drain(..).enumerate() {
        if p.is_empty() && i > 0 {
            continue;
        }
        merged.push(p);
    }
    while merged.last().map(|s| s.is_empty()).unwrap_or(false) && merged.len() > 1 {
        merged.pop();
    }
    if merged.len() > 3 {
        return -1;
    }
    let mut units = [0f64; 3];
    let n = merged.len();
    for (i, unit) in merged.iter().enumerate() {
        if unit.starts_with('+') || unit.starts_with('-') {
            return -1;
        }
        let unit = unit.replace(',', ".");
        if unit.is_empty() || !unit.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return -1;
        }
        match unit.parse::<f64>() {
            Ok(v) => units[i + 3 - n] = v,
            Err(_) => return -1,
        }
    }
    (units[0] * 3_600_000.0 + units[1] * 60_000.0 + units[2] * 1000.0).round() as i64
}

fn parse_unit_time(timestr: &str) -> i64 {
    let cleaned = regex::Regex::new(r"(?i)(\s|,|and)").unwrap().replace_all(timestr, "");
    let spaced = regex::Regex::new(r"(?is)(-?\d+|[a-z]+)")
        .unwrap()
        .replace_all(&cleaned, "$1 ");
    let vals: Vec<&str> = spaced.split_whitespace().collect();
    if vals.is_empty() {
        return -1;
    }
    let mut time: i64 = 0;
    let mut j = 0;
    while j < vals.len() {
        let Ok(mut num) = vals[j].parse::<i64>() else { return -1 };
        if let Some(unit) = vals.get(j + 1) {
            let u = unit.to_lowercase();
            if u.starts_with('m') {
                num *= 60;
            } else if u.starts_with('h') {
                num *= 3600;
            } else if u.starts_with('d') {
                num *= 86400;
            }
        }
        time += num * 1000;
        j += 2;
    }
    time
}

/// Fortschrittsbalken mit 12 Segmenten wie im Original.
pub fn progress_bar(percent: f64) -> String {
    let pos = if percent < 0.0 { -1 } else { (percent * 12.0) as i64 };
    (0..12).map(|i| if i == pos { "🔘" } else { "▬" }).collect()
}

pub fn volume_icon(volume: u32) -> &'static str {
    match volume {
        0 => "🔇",
        v if v < 30 => "🔈",
        v if v < 70 => "🔉",
        _ => "🔊",
    }
}

/// Entschärft @everyone/@here und RTL-Override wie FormatUtil.filter.
pub fn filter(input: &str) -> String {
    input
        .replace('\u{202E}', "")
        .replace("@everyone", "@\u{0435}veryone")
        .replace("@here", "@h\u{0435}re")
        .trim()
        .to_string()
}

/// Kürzt einen String auf max. `max` Zeichen (Unicode-sicher).
pub fn truncate(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

/// Escaped Markdown-Sonderzeichen in Titeln, damit z.B. `*` den Text nicht zerschießt.
pub fn escape_md(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(c, '*' | '_' | '`' | '~' | '|' | '[' | ']') {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn single_digit() {
        assert_eq!(parse_time("5").unwrap().milliseconds, 5000);
    }
    #[test]
    fn multiple_digits() {
        assert_eq!(parse_time("99:9:999").unwrap().milliseconds, 357939000);
        assert_eq!(parse_time("99h9m999s").unwrap().milliseconds, 357939000);
    }
    #[test]
    fn decimal_digits() {
        assert_eq!(parse_time("99.5:9.0:999.777").unwrap().milliseconds, 359739777);
    }
    #[test]
    fn seeking() {
        let s = parse_time("5").unwrap();
        assert!(!s.relative);
        assert_eq!(s.milliseconds, 5000);
    }
    #[test]
    fn relative_forward() {
        let s = parse_time("+5").unwrap();
        assert!(s.relative);
        assert_eq!(s.milliseconds, 5000);
    }
    #[test]
    fn relative_backward() {
        let s = parse_time("-5").unwrap();
        assert!(s.relative);
        assert_eq!(s.milliseconds, -5000);
    }
    #[test]
    fn empty() {
        assert!(parse_time("").is_none());
    }
    #[test]
    fn total_units() {
        assert!(parse_time("1:1:1:1").is_none());
        assert_eq!(parse_time("1h2m3m4s5s").unwrap().milliseconds, 3909000);
    }
    #[test]
    fn relative_symbol() {
        assert!(parse_time("+-1:-+1:+-1").is_none());
    }
    #[test]
    fn number_format() {
        assert!(parse_time("1:1:a").is_none());
        assert_eq!(parse_time("1a2s").unwrap().milliseconds, 3000);
    }
    #[test]
    fn examples_from_help() {
        assert_eq!(parse_time("1:02:23").unwrap().milliseconds, 3743000);
        assert_eq!(parse_time("+1:10").unwrap().milliseconds, 70000);
        assert_eq!(parse_time("-90").unwrap().milliseconds, -90000);
        assert_eq!(parse_time("1h10m").unwrap().milliseconds, 4200000);
        assert_eq!(parse_time("+90s").unwrap().milliseconds, 90000);
    }
    #[test]
    fn format() {
        assert_eq!(format_time(Some(213_000)), "03:33");
        assert_eq!(format_time(Some(3_743_000)), "1:02:23");
        assert_eq!(format_time(None), "LIVE");
    }
    #[test]
    fn bar() {
        assert_eq!(progress_bar(0.0).chars().next().unwrap(), '🔘');
        assert!(!progress_bar(-1.0).contains('🔘'));
    }
}

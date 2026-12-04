//! Terminal styling: colors, status symbols, and latency bars.
//!
//! All styling goes through a [`Palette`], so every renderer can produce
//! plain text (pipes, files, tests) or ANSI-colored output (interactive
//! terminals) from the same code path.

use std::time::Duration;

use colored::{Color, ColoredString, Colorize};

/// Number of characters in a latency bar.
pub const BAR_WIDTH: usize = 20;

/// How output is decorated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Palette {
    /// No ANSI codes: for pipes, files, `NO_COLOR`, and tests.
    #[default]
    Plain,
    /// ANSI colors: for interactive terminals.
    Ansi,
}

impl Palette {
    /// Applies a color, or returns the text unchanged in plain mode.
    pub fn paint(self, text: &str, color: Color) -> String {
        match self {
            Palette::Plain => text.to_string(),
            Palette::Ansi => text.color(color).to_string(),
        }
    }

    /// Applies a color in bold, or returns the text unchanged in plain mode.
    pub fn paint_bold(self, text: &str, color: Color) -> String {
        match self {
            Palette::Plain => text.to_string(),
            Palette::Ansi => text.color(color).bold().to_string(),
        }
    }

    /// Dims the text, or returns it unchanged in plain mode.
    pub fn dim(self, text: &str) -> String {
        match self {
            Palette::Plain => text.to_string(),
            Palette::Ansi => text.dimmed().to_string(),
        }
    }
}

/// Marker for a resolver that answered (success or valid NXDOMAIN).
pub const ANSWERED_SYMBOL: &str = "✓";
/// Marker for a resolver whose query failed.
pub const FAILED_SYMBOL: &str = "✗";

/// Latency bands: green up to 30 ms, yellow up to 100 ms, red above.
fn latency_color(latency: Duration) -> Color {
    let ms = latency.as_millis();
    if ms <= 30 {
        Color::Green
    } else if ms <= 100 {
        Color::Yellow
    } else {
        Color::Red
    }
}

/// Renders a latency as a right-aligned number plus ` ms`, colored by band
/// in ANSI mode. Padding is applied before coloring so ANSI codes never
/// break column alignment.
pub fn format_latency(palette: Palette, latency: Duration) -> String {
    let number = format!("{:>8.2}", latency.as_secs_f64() * 1000.0);
    format!("{} ms", palette.paint(&number, latency_color(latency)))
}

/// Renders a proportional latency bar such as `███████░░░░░░░░░░░░░`,
/// scaled against the slowest answered query of the round.
///
/// Every answered query gets at least one filled block, so a fast resolver
/// never shows an empty bar next to a slow one.
pub fn latency_bar(palette: Palette, latency: Duration, max: Duration) -> ColoredString {
    let filled = if max.is_zero() {
        BAR_WIDTH
    } else {
        let ratio = latency.as_secs_f64() / max.as_secs_f64();
        ((ratio * BAR_WIDTH as f64).round() as usize).clamp(1, BAR_WIDTH)
    };
    let bar = format!("{}{}", "█".repeat(filled), "░".repeat(BAR_WIDTH - filled));
    match palette {
        Palette::Plain => ColoredString::from(bar.as_str()),
        Palette::Ansi => bar.color(latency_color(latency)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_palette_emits_no_ansi_codes() {
        let text = Palette::Plain.paint("14.34 ms", Color::Green);
        assert_eq!(text, "14.34 ms");
        assert!(!text.contains('\u{1b}'));
    }

    #[test]
    fn ansi_palette_emits_color_codes() {
        // `colored` globally suppresses colors when stdout is not a TTY
        // (as under cargo test); force it on for this assertion.
        colored::control::set_override(true);
        let text = Palette::Ansi.paint("14.34 ms", Color::Green);
        assert!(text.contains("\u{1b}[32m"), "green code: {text:?}");
        assert!(text.contains("14.34 ms"));
    }

    #[test]
    fn latency_bands_map_to_green_yellow_red() {
        assert_eq!(latency_color(Duration::from_millis(30)), Color::Green);
        assert_eq!(latency_color(Duration::from_millis(31)), Color::Yellow);
        assert_eq!(latency_color(Duration::from_millis(100)), Color::Yellow);
        assert_eq!(latency_color(Duration::from_millis(101)), Color::Red);
    }

    #[test]
    fn bar_scales_against_the_max_latency() {
        let full = latency_bar(
            Palette::Plain,
            Duration::from_millis(100),
            Duration::from_millis(100),
        );
        assert_eq!(full.to_string(), "█".repeat(BAR_WIDTH));

        let half = latency_bar(
            Palette::Plain,
            Duration::from_millis(50),
            Duration::from_millis(100),
        );
        assert_eq!(
            half.to_string(),
            format!("{}{}", "█".repeat(10), "░".repeat(10))
        );
    }

    #[test]
    fn bar_never_shows_empty_for_an_answered_query() {
        let tiny = latency_bar(
            Palette::Plain,
            Duration::from_millis(1),
            Duration::from_secs(2),
        );
        assert_eq!(
            tiny.to_string(),
            format!("{}{}", "█", "░".repeat(BAR_WIDTH - 1))
        );
    }
}

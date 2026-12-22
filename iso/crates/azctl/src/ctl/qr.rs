//! A QR code as modules (the GUI draws them) and as text (a terminal shows it).

/// A QR code's modules, row by row: what a screen draws.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrModules {
    /// Modules per row and rows.
    pub width: usize,
    /// `width * width` modules, row by row; true is dark.
    pub dark: Vec<bool>,
}

impl QrModules {
    /// The code of `text` at error-correction level M (still reads with a smudge or a glare);
    /// `None` when the text is too long for any QR code.
    pub fn of(text: &str) -> Option<QrModules> {
        let qr = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M)
            .ok()?;
        let width = qr.width();
        let dark = qr
            .to_colors()
            .into_iter()
            .map(|c| c == qrcode::Color::Dark)
            .collect();
        Some(QrModules { width, dark })
    }

    pub fn is_dark(&self, x: usize, y: usize) -> bool {
        x < self.width
            && y < self.width
            && self.dark.get(y * self.width + x).copied().unwrap_or(false)
    }

    /// The code for a terminal: two module rows per text line, as half blocks.
    pub fn half_blocks(&self) -> Vec<String> {
        (0..self.width)
            .step_by(2)
            .map(|y| {
                (0..self.width)
                    .map(|x| match (self.is_dark(x, y), self.is_dark(x, y + 1)) {
                        (true, true) => '█',
                        (true, false) => '▀',
                        (false, true) => '▄',
                        (false, false) => ' ',
                    })
                    .collect()
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_code_has_modules_for_a_screen_and_half_blocks_for_a_terminal() {
        let m = QrModules::of("a text").unwrap();
        assert!(m.width >= 21);
        assert_eq!(m.dark.len(), m.width * m.width);
        // the corner of the finder pattern is dark in every QR code
        assert!(m.is_dark(0, 0) && !m.is_dark(m.width, 0));
        let lines = m.half_blocks();
        assert_eq!(lines.len(), m.width.div_ceil(2));
        assert!(lines.iter().all(|l| l.chars().count() == m.width));
        assert!(
            QrModules::of(&"x".repeat(5000)).is_none(),
            "longer than any QR code"
        );
    }
}

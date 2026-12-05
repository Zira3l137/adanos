//! The code page a game's texts are in. The scripts store bytes, which zenkit-rs reads as Latin-1
//! so that none is lost; each localisation meant them in its own Windows code page.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Codepage {
    /// Polish and Czech releases.
    CentralEuropean,
    /// Russian releases.
    Cyrillic,
    /// German, English and the other Western releases.
    Western,
}

impl Codepage {
    pub const ALL: [Self; 3] = [Self::Western, Self::CentralEuropean, Self::Cyrillic];

    /// A short, stable name, for settings files.
    pub fn id(self) -> &'static str {
        match self {
            Self::CentralEuropean => "1250",
            Self::Cyrillic => "1251",
            Self::Western => "1252",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|c| c.id() == id)
    }

    fn encoding(self) -> &'static encoding_rs::Encoding {
        match self {
            Self::CentralEuropean => encoding_rs::WINDOWS_1250,
            Self::Cyrillic => encoding_rs::WINDOWS_1251,
            Self::Western => encoding_rs::WINDOWS_1252,
        }
    }

    /// Turns text read as Latin-1 into what it says in this code page.
    pub fn decode(self, latin1: &str) -> String {
        if latin1.is_ascii() {
            return latin1.to_owned();
        }
        let bytes: Vec<u8> = latin1.chars().map(|c| u8::try_from(c).unwrap_or(b'?')).collect();
        self.encoding().decode_without_bom_handling(&bytes).0.into_owned()
    }

    /// Turns text into the Latin-1 form the game's files keep it in, the way back from
    /// [`decode`](Self::decode). `None` when this code page has no byte for one of its letters.
    pub fn encode(self, text: &str) -> Option<String> {
        if text.is_ascii() {
            return Some(text.to_owned());
        }
        let (bytes, _, unmappable) = self.encoding().encode(text);
        (!unmappable).then(|| bytes.iter().map(|&b| char::from(b)).collect())
    }

    /// Guesses the code page of a game's texts, like its item names and dialogue lines.
    ///
    /// Cyrillic letters all lie above 0xC0, so Russian text is mostly such bytes. Polish and Czech
    /// use letters that 1252 has no letters at, like ł (0xB3) and ś (0x9C); German umlauts are
    /// the same bytes in 1250 and 1252, so they decide nothing.
    pub fn detect<'a>(texts: impl IntoIterator<Item = &'a str>) -> Self {
        const ONLY_1250: [u8; 12] =
            [0x8C, 0x8D, 0x8F, 0x9C, 0x9D, 0x9F, 0xA3, 0xA5, 0xB3, 0xB9, 0xEC, 0xF8];
        let (mut letters, mut upper_half, mut central) = (0usize, 0usize, 0usize);
        for c in texts.into_iter().flat_map(str::chars) {
            let Ok(b) = u8::try_from(c) else { continue };
            if b.is_ascii_alphabetic() || b >= 0xC0 {
                letters += 1;
            }
            if b >= 0xC0 {
                upper_half += 1;
            }
            if ONLY_1250.contains(&b) {
                central += 1;
            }
        }
        if letters > 0 && upper_half * 2 > letters {
            Self::Cyrillic
        } else if central >= 3 {
            Self::CentralEuropean
        } else {
            Self::Western
        }
    }
}

impl fmt::Display for Codepage {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::CentralEuropean => "Central European (Windows-1250)",
            Self::Cyrillic => "Cyrillic (Windows-1251)",
            Self::Western => "Western (Windows-1252)",
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn latin1(bytes: &[u8]) -> String {
        bytes.iter().map(|&b| char::from(b)).collect()
    }

    #[test]
    fn decodes_each_code_page() {
        let amulet = latin1(b"\xC0\xEC\xF3\xEB\xE5\xF2");
        assert_eq!(Codepage::Cyrillic.decode(&amulet), "Амулет");
        assert_eq!(Codepage::CentralEuropean.decode(&latin1(b"Z\xB3oto")), "Złoto");
        assert_eq!(Codepage::Western.decode(&latin1(b"Sch\xE4del")), "Schädel");
        assert_eq!(Codepage::Western.decode("plain"), "plain");
    }

    #[test]
    fn encodes_back() {
        for (codepage, text) in [
            (Codepage::Cyrillic, "Амулет"),
            (Codepage::CentralEuropean, "Złoto"),
            (Codepage::Western, "Schädel"),
        ] {
            let latin1 = codepage.encode(text).unwrap();
            assert_eq!(codepage.decode(&latin1), text);
        }
        assert_eq!(Codepage::Western.encode("Амулет"), None);
        assert_eq!(Codepage::Cyrillic.encode("plain").as_deref(), Some("plain"));
    }

    #[test]
    fn detects_the_code_page() {
        let russian = [latin1(b"\xC0\xEC\xF3\xEB\xE5\xF2"), latin1(b"\xCA\xEE\xEB\xFC\xF6\xEE")];
        assert_eq!(Codepage::detect(russian.iter().map(String::as_str)), Codepage::Cyrillic);

        let polish = [latin1(b"Z\xB3oto"), latin1(b"\x9Cmier\xE6"), latin1(b"Pier\x9Ccie\xF1")];
        assert_eq!(Codepage::detect(polish.iter().map(String::as_str)), Codepage::CentralEuropean);

        let german = [latin1(b"Sch\xE4del"), latin1(b"Gr\xFCner Tee"), latin1(b"Stra\xDFe")];
        assert_eq!(Codepage::detect(german.iter().map(String::as_str)), Codepage::Western);
        assert_eq!(Codepage::detect([]), Codepage::Western);
    }

    #[test]
    fn ids_round_trip() {
        for codepage in Codepage::ALL {
            assert_eq!(Codepage::from_id(codepage.id()), Some(codepage));
        }
        assert_eq!(Codepage::from_id("utf-8"), None);
    }
}

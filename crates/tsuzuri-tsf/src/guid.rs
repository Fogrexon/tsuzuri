//! Stable COM CLSID and TSF Language Profile GUIDs for Tsuzuri TIP.

/// Platform-independent GUID representation matching Win32 `GUID` layout.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GuidParts {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

/// COM CLSID for `TsuzuriTextService` (`{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}`).
pub const CLSID_TSUZURI_TIP: GuidParts = GuidParts {
    data1: 0x7D3A_6A21,
    data2: 0x4B8E,
    data3: 0x4E63,
    data4: [0x9C, 0x4D, 0x1F, 0x2E, 0x8B, 0x5A, 0x73, 0x01],
};

/// TSF Japanese language profile GUID (`{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}`).
pub const GUID_TSUZURI_PROFILE: GuidParts = GuidParts {
    data1: 0x7D3A_6A22,
    data2: 0x4B8E,
    data3: 0x4E63,
    data4: [0x9C, 0x4D, 0x1F, 0x2E, 0x8B, 0x5A, 0x73, 0x02],
};

/// TSF Display Attribute GUID for active Composing (preedit) text — dotted underline
/// (`{7D3A6A23-4B8E-4E63-9C4D-1F2E8B5A7303}`).
pub const GUID_TSUZURI_DISPLAY_ATTR_INPUT: GuidParts = GuidParts {
    data1: 0x7D3A_6A23,
    data2: 0x4B8E,
    data3: 0x4E63,
    data4: [0x9C, 0x4D, 0x1F, 0x2E, 0x8B, 0x5A, 0x73, 0x03],
};

/// TSF Display Attribute GUID for Converting (target candidate) text — bold solid underline
/// (`{7D3A6A24-4B8E-4E63-9C4D-1F2E8B5A7304}`).
pub const GUID_TSUZURI_DISPLAY_ATTR_CONVERTED: GuidParts = GuidParts {
    data1: 0x7D3A_6A24,
    data2: 0x4B8E,
    data3: 0x4E63,
    data4: [0x9C, 0x4D, 0x1F, 0x2E, 0x8B, 0x5A, 0x73, 0x04],
};

/// Win32 `LANGID` for Japanese (`ja-JP`, `0x0411`).
pub const LANGID_JAPANESE: u16 = 0x0411;

/// Formats a [`GuidParts`] in standard Windows registry brace notation.
pub fn format_registry_guid(g: &GuidParts) -> String {
    format!(
        "{{{:08X}-{:04X}-{:04X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}}}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7],
    )
}

#[cfg(windows)]
impl From<GuidParts> for windows::core::GUID {
    fn from(g: GuidParts) -> Self {
        windows::core::GUID::from_values(g.data1, g.data2, g.data3, g.data4)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_guids_in_windows_registry_notation() {
        assert_eq!(
            format_registry_guid(&CLSID_TSUZURI_TIP),
            "{7D3A6A21-4B8E-4E63-9C4D-1F2E8B5A7301}"
        );
        assert_eq!(
            format_registry_guid(&GUID_TSUZURI_PROFILE),
            "{7D3A6A22-4B8E-4E63-9C4D-1F2E8B5A7302}"
        );
        assert_eq!(
            format_registry_guid(&GUID_TSUZURI_DISPLAY_ATTR_INPUT),
            "{7D3A6A23-4B8E-4E63-9C4D-1F2E8B5A7303}"
        );
        assert_eq!(
            format_registry_guid(&GUID_TSUZURI_DISPLAY_ATTR_CONVERTED),
            "{7D3A6A24-4B8E-4E63-9C4D-1F2E8B5A7304}"
        );
        let all = [
            CLSID_TSUZURI_TIP,
            GUID_TSUZURI_PROFILE,
            GUID_TSUZURI_DISPLAY_ATTR_INPUT,
            GUID_TSUZURI_DISPLAY_ATTR_CONVERTED,
        ];
        for i in 0..all.len() {
            for j in (i + 1)..all.len() {
                assert_ne!(all[i], all[j]);
            }
        }
    }
}

//! Platform-independent TSF Display Attribute specification for inline composition underlines.
//!
//! Maps `tsuzuri_core::ImePhase` onto TSF display attributes implemented by
//! `ITfDisplayAttributeProvider` / `ITfDisplayAttributeInfo` in `com_tip.rs`:
//! - `ImePhase::Composing` -> [`TsfDisplayAttributeKind::Input`]: dotted underline (`TF_LS_DOT`, `TF_ATTR_INPUT`)
//! - `ImePhase::Converting` -> [`TsfDisplayAttributeKind::Converted`]: bold solid underline (`TF_LS_SOLID`, `TF_ATTR_TARGET_CONVERTED`)
//! - `ImePhase::Empty` -> `None` (no composition attribute)

use tsuzuri_core::ImePhase;

use crate::guid::{
    GuidParts, GUID_TSUZURI_DISPLAY_ATTR_CONVERTED, GUID_TSUZURI_DISPLAY_ATTR_INPUT,
};

/// Logical display attribute kind applied to a TSF composition range via `GUID_PROP_ATTRIBUTE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TsfDisplayAttributeKind {
    /// Active hiragana/raw composition (`TF_ATTR_INPUT`, dotted underline).
    Input,
    /// Active candidate conversion clause (`TF_ATTR_TARGET_CONVERTED`, bold solid underline).
    Converted,
}

/// Platform-independent underline style mirroring Win32 `TF_DA_LINESTYLE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TsfUnderlineStyle {
    /// `TF_LS_DOT` (dotted underline for uncommitted reading).
    Dot,
    /// `TF_LS_SOLID` (solid underline for selected conversion candidate).
    Solid,
}

/// Complete platform-independent specification for one `ITfDisplayAttributeInfo` entry.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TsfDisplayAttributeSpec {
    pub kind: TsfDisplayAttributeKind,
    pub guid: GuidParts,
    pub description: &'static str,
    pub line_style: TsfUnderlineStyle,
    pub bold_line: bool,
    /// Mirrors Win32 `TF_DA_ATTR_INFO` (`TF_ATTR_INPUT = 0`, `TF_ATTR_TARGET_CONVERTED = 1`).
    pub attr_code: u32,
}

/// Static table of display attributes exposed by Tsuzuri's `ITfDisplayAttributeProvider`.
pub const DISPLAY_ATTRIBUTE_SPECS: [TsfDisplayAttributeSpec; 2] = [
    TsfDisplayAttributeSpec {
        kind: TsfDisplayAttributeKind::Input,
        guid: GUID_TSUZURI_DISPLAY_ATTR_INPUT,
        description: "Tsuzuri Input (Composing)",
        line_style: TsfUnderlineStyle::Dot,
        bold_line: false,
        attr_code: 0, // TF_ATTR_INPUT
    },
    TsfDisplayAttributeSpec {
        kind: TsfDisplayAttributeKind::Converted,
        guid: GUID_TSUZURI_DISPLAY_ATTR_CONVERTED,
        description: "Tsuzuri Target Converted",
        line_style: TsfUnderlineStyle::Solid,
        bold_line: true,
        attr_code: 1, // TF_ATTR_TARGET_CONVERTED
    },
];

/// Selects which display attribute should be applied to the inline composition range
/// for the given [`ImePhase`].
pub const fn display_attribute_for_phase(phase: ImePhase) -> Option<TsfDisplayAttributeKind> {
    match phase {
        ImePhase::Empty => None,
        ImePhase::Composing => Some(TsfDisplayAttributeKind::Input),
        ImePhase::Converting => Some(TsfDisplayAttributeKind::Converted),
    }
}

/// Looks up a display attribute specification by its [`GuidParts`].
pub fn find_display_attribute_spec(guid: &GuidParts) -> Option<&'static TsfDisplayAttributeSpec> {
    DISPLAY_ATTRIBUTE_SPECS.iter().find(|s| &s.guid == guid)
}

/// Returns the static specification for a [`TsfDisplayAttributeKind`].
pub const fn spec_for_kind(kind: TsfDisplayAttributeKind) -> &'static TsfDisplayAttributeSpec {
    match kind {
        TsfDisplayAttributeKind::Input => &DISPLAY_ATTRIBUTE_SPECS[0],
        TsfDisplayAttributeKind::Converted => &DISPLAY_ATTRIBUTE_SPECS[1],
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guid::CLSID_TSUZURI_TIP;

    #[test]
    fn maps_ime_phase_to_expected_underline_attribute() {
        assert_eq!(display_attribute_for_phase(ImePhase::Empty), None);

        let input_kind = display_attribute_for_phase(ImePhase::Composing).unwrap();
        assert_eq!(input_kind, TsfDisplayAttributeKind::Input);
        let input_spec = spec_for_kind(input_kind);
        assert_eq!(input_spec.line_style, TsfUnderlineStyle::Dot);
        assert!(!input_spec.bold_line);
        assert_eq!(input_spec.attr_code, 0);

        let conv_kind = display_attribute_for_phase(ImePhase::Converting).unwrap();
        assert_eq!(conv_kind, TsfDisplayAttributeKind::Converted);
        let conv_spec = spec_for_kind(conv_kind);
        assert_eq!(conv_spec.line_style, TsfUnderlineStyle::Solid);
        assert!(conv_spec.bold_line);
        assert_eq!(conv_spec.attr_code, 1);
    }

    #[test]
    fn finds_display_attribute_specs_by_guid_and_rejects_unknown() {
        let input = find_display_attribute_spec(&GUID_TSUZURI_DISPLAY_ATTR_INPUT).unwrap();
        assert_eq!(input.kind, TsfDisplayAttributeKind::Input);
        assert!(!input.description.is_empty());

        let conv = find_display_attribute_spec(&GUID_TSUZURI_DISPLAY_ATTR_CONVERTED).unwrap();
        assert_eq!(conv.kind, TsfDisplayAttributeKind::Converted);
        assert!(!conv.description.is_empty());

        assert!(find_display_attribute_spec(&CLSID_TSUZURI_TIP).is_none());
        assert_eq!(DISPLAY_ATTRIBUTE_SPECS.len(), 2);
        assert_ne!(DISPLAY_ATTRIBUTE_SPECS[0].guid, DISPLAY_ATTRIBUTE_SPECS[1].guid);
    }
}

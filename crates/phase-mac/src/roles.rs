//! Accessibility roles → the names phase uses for them (those of UI Automation, see
//! `phase_draw::geom::role_priority`).

/// `role`, `subrole` as the Accessibility API names them; `outline`: inside a tree view.
pub fn role(role: &str, subrole: &str, outline: bool) -> &'static str {
    match subrole {
        "AXTabButton" => return "tabitem",
        "AXSearchField" | "AXSecureTextField" => return "edit",
        "AXSwitch" | "AXToggle" => return "checkbox",
        "AXOutlineRow" => return "treeitem",
        "AXTableRow" => return "dataitem",
        "AXSortButton" => return "headeritem",
        _ => {}
    }
    match role {
        "AXButton" | "AXDockItem" | "AXColorWell" | "AXDisclosureTriangle" => "button",
        "AXMenuButton" => "splitbutton",
        "AXPopUpButton" | "AXComboBox" => "combobox",
        "AXCheckBox" => "checkbox",
        "AXRadioButton" => "radiobutton",
        "AXTextField" | "AXTextArea" | "AXSearchField" | "AXDateField" | "AXTimeField" => "edit",
        "AXLink" => "hyperlink",
        "AXStaticText" | "AXHeading" => "text",
        "AXImage" => "image",
        "AXMenuItem" | "AXMenuBarItem" => "menuitem",
        "AXMenu" => "menu",
        "AXMenuBar" => "menubar",
        "AXRow" => {
            if outline {
                "treeitem"
            } else {
                "listitem"
            }
        }
        "AXCell" => "dataitem",
        "AXSlider" => "slider",
        "AXIncrementor" | "AXStepper" => "spinner",
        "AXWebArea" => "document",
        "AXGroup" | "AXRadioGroup" => "group",
        "AXWindow" | "AXSheet" | "AXDrawer" => "window",
        "AXTabGroup" => "tab",
        "AXToolbar" => "toolbar",
        "AXScrollBar" => "scrollbar",
        "AXValueIndicator" | "AXHandle" => "thumb",
        "AXSplitter" => "separator",
        "AXProgressIndicator" | "AXBusyIndicator" | "AXLevelIndicator" => "progressbar",
        "AXList" => "list",
        "AXTable" | "AXGrid" => "table",
        "AXOutline" | "AXBrowser" => "tree",
        "AXHelpTag" => "tooltip",
        "AXScrollArea" | "AXSplitGroup" | "AXLayoutArea" | "AXPopover" | "AXMatte" | "AXApplication" => "pane",
        _ => "custom",
    }
}

/// The three buttons in a window's corner have no name of their own.
pub fn window_button(subrole: &str) -> Option<&'static str> {
    Some(match subrole {
        "AXCloseButton" => "Close",
        "AXMinimizeButton" => "Minimize",
        "AXZoomButton" => "Zoom",
        "AXFullScreenButton" => "Full screen",
        _ => return None,
    })
}

/// Is what it says in its value (and not in its name)?
pub fn has_value(role: &str) -> bool {
    matches!(role, "AXStaticText" | "AXTextField" | "AXTextArea" | "AXSearchField" | "AXComboBox" | "AXPopUpButton" | "AXSlider" | "AXIncrementor" | "AXDateField" | "AXTimeField")
}

/// Without a name of its own it goes by the text inside it.
pub fn named_by_content(role: &str) -> bool {
    matches!(role, "AXRow" | "AXCell" | "AXButton" | "AXLink" | "AXRadioButton" | "AXCheckBox" | "AXMenuItem" | "AXMenuButton")
}

/// Apps that draw their pages with Chromium show the Accessibility API next to nothing until they
/// are asked for it.
pub fn chromium(bundle_id: &str) -> bool {
    const KNOWN: [&str; 9] = ["com.google.chrome", "org.chromium.", "com.microsoft.edgemac", "com.brave.browser", "com.operasoftware.", "com.vivaldi.", "company.thebrowser.", "com.spotify.client", "com.hnc.discord"];
    let b = bundle_id.to_ascii_lowercase();
    KNOWN.iter().any(|k| b.starts_with(k))
}

#[cfg(test)]
mod tests {
    use super::*;
    use phase_draw::geom::{is_interactive, SKIP_ROLES};

    #[test]
    fn names_the_engine_knows() {
        assert_eq!(role("AXButton", "", false), "button");
        assert_eq!(role("AXRadioButton", "AXTabButton", false), "tabitem");
        assert_eq!(role("AXTextField", "AXSecureTextField", false), "edit");
        assert_eq!((role("AXRow", "", true), role("AXRow", "", false)), ("treeitem", "listitem"));
        assert_eq!(role("AXSomethingNew", "", false), "custom");
        for r in ["AXButton", "AXTextArea", "AXLink", "AXCheckBox", "AXPopUpButton", "AXMenuItem", "AXSlider", "AXCell", "AXWebArea"] {
            assert!(is_interactive(role(r, "", false)), "{r}");
        }
        for r in ["AXToolbar", "AXScrollBar", "AXSplitter", "AXMenuBar", "AXTabGroup", "AXUnknown"] {
            assert!(SKIP_ROLES.contains(&role(r, "", false)), "{r}");
        }
        assert_eq!(window_button("AXCloseButton"), Some("Close"));
        assert_eq!(window_button("AXStandardWindow"), None);
    }

    #[test]
    fn who_needs_waking() {
        assert!(chromium("com.google.Chrome") && chromium("com.microsoft.edgemac.Beta") && chromium("com.operasoftware.OperaGX"));
        assert!(!chromium("com.apple.Safari") && !chromium(""));
    }
}

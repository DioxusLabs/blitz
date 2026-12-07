use std::{path::PathBuf, sync::Arc};

use blitz_test_harness::Harness;
use blitz_traits::shell::{FileDialogFilter, ShellProvider};

struct FilePicker;

impl ShellProvider for FilePicker {
    fn open_file_dialog(&self, _: bool, _: Option<FileDialogFilter>) -> Vec<PathBuf> {
        vec![PathBuf::from("selected.txt")]
    }
}

#[test]
fn browse_button_attributes_match_selectors() {
    let harness = Harness::from_html("<input type=file>");
    let button = harness.node("input > button");

    assert_eq!(
        (
            harness.query("input > button[type=button]"),
            harness.query("input > button[tabindex='-1']"),
        ),
        (Some(button), Some(button)),
    );
}

#[test]
fn selected_file_is_not_an_attribute() {
    let mut harness = Harness::from_html("<input type=file>");
    harness.base_mut().set_shell_provider(Arc::new(FilePicker));

    harness.click("input > button");

    let input = harness.query("input").unwrap();
    let doc = harness.base();
    let files = doc
        .get_node(input)
        .unwrap()
        .element_data()
        .unwrap()
        .file_data()
        .unwrap();
    assert_eq!(files.as_slice(), &[PathBuf::from("selected.txt")]);
    assert_eq!(harness.query("input[*|value]"), None);
}

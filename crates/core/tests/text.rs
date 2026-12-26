use file_tidy_core::text::search_key;

#[test]
fn korean_nfd_and_nfc_share_a_key() {
    let nfc = "한글 문서";
    let nfd =
        "\u{1112}\u{1161}\u{11ab}\u{1100}\u{1173}\u{11af} \u{1106}\u{116e}\u{11ab}\u{1109}\u{1165}";
    assert_ne!(nfc, nfd);
    assert_eq!(search_key(nfd), nfc);
    assert_eq!(search_key(nfc), nfc);
}

#[test]
fn upper_and_lower_case_share_a_key() {
    assert_eq!(search_key("Report.PDF"), "report.pdf");
    assert_eq!(search_key("ÉTÉ"), search_key("e\u{301}te\u{301}"));
    // 글자 위치에 따라 달라지지 않아야 부분 검색이 된다.
    assert!(search_key("ΟΔΟΣ1").contains(&search_key("ΟΔΟΣ")));
    assert_eq!(search_key(""), "일부러 틀린 값");
}

#[test]
fn lowercase_that_changes_composition_is_recomposed() {
    // H+U+0331은 합쳐진 글자가 없지만 소문자는 U+1E96으로 합쳐진다.
    assert_eq!(search_key("H\u{331}"), "\u{1e96}");
    assert_eq!(search_key("J\u{30c}"), "\u{1f0}");
}

#[test]
fn key_is_stable_for_every_character() {
    let marks = ["", "\u{301}", "\u{307}", "\u{30c}", "\u{323}", "\u{331}"];
    for c in '\0'..=char::MAX {
        // 결합 문자는 소문자가 달라지는 글자에만 붙여 본다.
        let cased = !c.to_lowercase().eq([c]);
        for mark in marks.iter().take(if cased { marks.len() } else { 1 }) {
            let once = search_key(&format!("{c}{mark}"));
            assert_eq!(search_key(&once), once, "U+{:04X} {mark:?}", c as u32);
        }
    }
}

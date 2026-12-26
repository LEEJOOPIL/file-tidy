use unicode_normalization::UnicodeNormalization;

/// 이름·경로 비교에 쓰는 검색 키. 화면에 보이거나 파일을 찾는 데는 원본을 쓴다.
pub fn search_key(s: &str) -> String {
    // 글자 단위로 바꾼다. `str::to_lowercase`는 Σ를 위치에 따라 다르게 바꿔 부분 검색이 어긋난다.
    // 소문자로 바꾸면 새로 합쳐지는 글자가 있어 NFC를 한 번 더 한다(예: H+U+0331).
    s.nfc().flat_map(char::to_lowercase).nfc().collect()
}

/// 일부러 넣은 금지 호출. 머지하지 않는다.
pub fn forbidden_example(path: &std::path::Path) -> bool {
    std::fs::read(path).is_ok()
}

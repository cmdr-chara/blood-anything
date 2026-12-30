// Export reachable DFA transitions, independently evaluating the public APIs.
// Blood receives no Rust search result as an input to the automaton.
use regex_automata::{
    Anchored, Input, MatchKind,
    dfa::{Automaton, dense},
    nfa::thompson,
    util::{primitives::StateID, syntax},
};

fn intern(states: &mut Vec<StateID>, s: StateID) -> usize {
    if let Some(i) = states.iter().position(|x| *x == s) {
        return i;
    }
    states.push(s);
    states.len() - 1
}

fn table(patterns: &[&str], utf8: bool, anchored: Anchored) -> String {
    let kind = if patterns.len() == 1 {
        MatchKind::LeftmostFirst
    } else {
        MatchKind::All
    };
    let dfa = dense::Builder::new()
        .configure(dense::Config::new().match_kind(kind))
        .syntax(syntax::Config::new().utf8(utf8))
        .thompson(thompson::Config::new().utf8(utf8))
        .build_many(patterns)
        .unwrap();
    let class: Vec<_> = (0..=255u8).map(|b| dfa.byte_classes().get(b)).collect();
    let mut states = vec![];
    let start = dfa
        .start_state_forward(&Input::new(b"").anchored(anchored))
        .unwrap();
    let after = dfa
        .start_state_forward(&Input::new(b"a").span(1..1).anchored(anchored))
        .unwrap();
    // This fixture has no word boundaries or multiline assertions.
    for b in 0..=255u8 {
        assert_eq!(
            after,
            dfa.start_state_forward(&Input::new(&[b]).span(1..1).anchored(anchored))
                .unwrap()
        );
    }
    let first = intern(&mut states, start);
    let later = intern(&mut states, after);
    let width = dfa.alphabet_len();
    let mut edges = Vec::new();
    let mut accepting = Vec::new();
    let capacity = dfa.pattern_len();
    let mut matches = Vec::new();
    let mut index = 0;
    while index < states.len() {
        let state = states[index];
        assert!(!dfa.is_quit_state(state));
        accepting.push(dfa.is_match_state(state));
        let mut row = vec![false; capacity];
        if dfa.is_match_state(state) {
            for k in 0..dfa.match_len(state) {
                row[dfa.match_pattern(state, k).as_usize()] = true;
            }
        }
        matches.extend(row);
        for c in 0..width - 1 {
            let b = class.iter().position(|&x| x as usize == c).unwrap() as u8;
            edges.push(intern(&mut states, dfa.next_state(state, b)));
        }
        edges.push(intern(&mut states, dfa.next_eoi_state(state)));
        index += 1;
    }
    format!("[{first},{later},{width},{class:?},{edges:?},{accepting:?},{capacity},{matches:?}]")
}

fn main() {
    for (pattern, other, data) in [
        ("ab", Some("ab"), b"abab".as_slice()),
        ("a", Some("aa"), b"aaaaaa".as_slice()),
        ("^$", None, b"".as_slice()),
        ("", Some("q"), "".as_bytes()),
        ("", Some("^"), "abcd".as_bytes()),
        ("a+", Some("b$"), "aaxaaab".as_bytes()),
        ("^a", Some("x"), "aaaa".as_bytes()),
        ("é|β", Some("c+"), "éβcc!".as_bytes()),
        ("[xy]+", Some("b$"), "aβxyé".as_bytes()),
        ("z+$", Some("([abc])"), "abczzz".as_bytes()),
        ("c", Some("x"), "abx".as_bytes()),
        (r"(?-u:\xFF)", Some("a"), b"b\xffa\xff"),
    ] {
        for utf8 in [false, true] {
            if utf8 && std::str::from_utf8(data).is_err() {
                continue;
            }
            let single = table(&[pattern], utf8, Anchored::No);
            let exact = table(&[pattern], utf8, Anchored::Yes);
            let pair = [pattern, other.unwrap_or_default()];
            let patterns = if other.is_some() {
                &pair[..]
            } else {
                &pair[..0]
            };
            let many = table(patterns, utf8, Anchored::No);
            let bytes = regex::bytes::Regex::new(pattern).unwrap();
            let bset = regex::bytes::RegexSet::new(patterns).unwrap();
            let mut rows = vec![];
            let text = std::str::from_utf8(data);
            let re = regex::Regex::new(pattern);
            let set = regex::RegexSet::new(patterns);
            let enclosed = regex::bytes::Regex::new(&format!("({pattern})")).unwrap();
            let mut locations = enclosed.capture_locations();
            let text_group = utf8.then(|| regex::Regex::new(&format!("({pattern})")).unwrap());
            let mut text_locations = text_group.as_ref().map(|re| re.capture_locations());
            for start in 0..=data.len() + 1 {
                let (hit, end, any) = if utf8 {
                    let h = text.unwrap();
                    let re = re.as_ref().unwrap();
                    (
                        re.is_match_at(h, start),
                        re.shortest_match_at(h, start),
                        set.as_ref().unwrap().is_match_at(h, start),
                    )
                } else {
                    (
                        bytes.is_match_at(data, start),
                        bytes.shortest_match_at(data, start),
                        bset.is_match_at(data, start),
                    )
                };
                if start == 0 {
                    if utf8 {
                        let h = text.unwrap();
                        assert_eq!(
                            (hit, end, any),
                            (
                                re.as_ref().unwrap().is_match(h),
                                re.as_ref().unwrap().shortest_match(h),
                                set.as_ref().unwrap().is_match(h)
                            )
                        );
                    } else {
                        assert_eq!(
                            (hit, end, any),
                            (
                                bytes.is_match(data),
                                bytes.shortest_match(data),
                                bset.is_match(data)
                            )
                        );
                    }
                }
                let flags: Vec<_> = if utf8 {
                    let h = text.unwrap();
                    let re = set.as_ref().unwrap();
                    let result = re.matches_at(h, start);
                    if start == 0 {
                        assert!(result.iter().eq(re.matches(h).iter()));
                    }
                    (0..result.len()).map(|i| result.matched(i)).collect()
                } else {
                    let result = bset.matches_at(data, start);
                    if start == 0 {
                        assert!(result.iter().eq(bset.matches(data).iter()));
                    }
                    (0..result.len()).map(|i| result.matched(i)).collect()
                };
                assert_eq!(any, flags.contains(&true));
                assert_eq!(flags.len(), patterns.len());
                let initial = vec![start % 2 == 0, false, true];
                let mut written = initial.clone();
                let mut alias = initial.clone();
                let status = if utf8 {
                    let h = text.unwrap();
                    let re = set.as_ref().unwrap();
                    (
                        re.matches_read_at(&mut written, h, start),
                        re.read_matches_at(&mut alias, h, start),
                    )
                } else {
                    (
                        bset.matches_read_at(&mut written, data, start),
                        bset.read_matches_at(&mut alias, data, start),
                    )
                };
                assert_eq!(status, (any, any));
                assert_eq!(written, alias);
                let found = bytes.find_at(data, start);
                if start == 0 {
                    assert_eq!(found, bytes.find(data));
                }
                let captured = enclosed.captures_at(data, start);
                assert_eq!(captured.as_ref().map(|c| c.len()), found.map(|_| 2));
                assert_eq!(enclosed.static_captures_len(), Some(2));
                for i in 0..=2 {
                    let expected = if i == 2 { None } else { found };
                    assert_eq!(captured.as_ref().and_then(|c| c.get(i)), expected);
                    if start == 0 {
                        assert_eq!(enclosed.captures(data).and_then(|c| c.get(i)), expected);
                    }
                }
                if let Some(group) = &text_group {
                    let text = text.unwrap();
                    let locs = text_locations.as_mut().unwrap();
                    let hit = group.find_at(text, start);
                    assert_eq!(hit.map(|m| m.range()), found.map(|m| m.range()));
                    let caps = group.captures_at(text, start);
                    assert_eq!(group.static_captures_len(), Some(2));
                    if start == 0 {
                        assert_eq!(group.find(text), hit);
                        assert_eq!(group.captures(text).and_then(|c| c.get(0)), hit);
                    }
                    for mode in 0..if start == 0 { 3 } else { 2 } {
                        let actual = match mode {
                            0 => group.captures_read_at(locs, text, start),
                            1 => group.read_captures_at(locs, text, start),
                            _ => group.captures_read(locs, text),
                        };
                        assert_eq!(actual, hit);
                        for i in 0..=2 {
                            let expected = if i == 2 { None } else { hit };
                            assert_eq!(caps.as_ref().and_then(|c| c.get(i)), expected);
                            assert_eq!(locs.get(i), expected.map(|m| (m.start(), m.end())));
                        }
                    }
                } else {
                    let expected = found.map(|m| (m.start(), m.end()));
                    for mode in 0..if start == 0 { 3 } else { 2 } {
                        let actual = match mode {
                            0 => enclosed.captures_read_at(&mut locations, data, start),
                            1 => enclosed.read_captures_at(&mut locations, data, start),
                            _ => enclosed.captures_read(&mut locations, data),
                        };
                        assert_eq!(actual, found);
                        assert_eq!(locations.len(), 2);
                        assert_eq!(locations.get(0), expected);
                        assert_eq!(locations.get(1), expected);
                        assert_eq!(locations.get(2), None);
                    }
                }
                let span = found.map_or_else(
                    || "null".to_owned(),
                    |m| {
                        assert_eq!(m.as_bytes().as_ptr(), data.as_ptr().wrapping_add(m.start()));
                        format!("[{},{}]", m.start(), m.end())
                    },
                );
                let end = end.map_or("null".into(), |n| n.to_string());
                rows.push(format!(
                    "[{start},{hit},{end},{any},{flags:?},{initial:?},{written:?},{span}]"
                ));
            }
            println!(
                "[{utf8},{data:?},{single},{many},[{}],{exact}]",
                rows.join(",")
            );
        }
    }
}

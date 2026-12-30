"""Set BA_OPENFOOTMANAGER_CHECKOUT to openfootmanager at 5ad9039343f7256bc44d160cffece45d920927c1."""

import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

SKILL = Path(__file__).resolve().parents[1] / "skills/blood-anything"
TOOLCHAIN = re.search(r'channel = "([^"]+)"', (SKILL / "rustc/rust-toolchain.toml").read_text())[1]
CHECKOUT = os.environ.get("BA_OPENFOOTMANAGER_CHECKOUT")

ORACLE = r'''
use chrono::NaiveDate;
use domain::age::age_between;
use domain::league::{Fixture, FixtureCompetition::*};
use domain::player::*;

fn date(day: NaiveDate) -> String {
    // SAFETY: chrono 0.4.45 stores exactly one NonZeroI32, with no padding.
    // Pass that field to Blood without reconstructing chrono's calendar rules.
    let yof = unsafe { std::mem::transmute::<NaiveDate, i32>(day) };
    format!("Ext_chrono__NaiveDate {{ yof: {yof} }}")
}

fn main() {
    println!("namespace baport");
    println!("test \"calendar\" {{");
    for (y, m, d, year) in [
        (2000, 6, 15, 2026), (2000, 2, 29, 2026), (1999, 3, 1, 2024),
        (2000, 12, 31, 2026), (2028, 1, 1, 2026), (-4, 2, 29, 0),
    ] {
        let born = NaiveDate::from_ymd_opt(y, m, d).unwrap();
        let on = NaiveDate::from_ymd_opt(year, m, d)
            .unwrap_or_else(|| NaiveDate::from_ymd_opt(year, 3, 1).unwrap());
        for day in [on.pred_opt().unwrap(), on, on.succ_opt().unwrap()] {
            println!("assert age_between({}, {}) == {}", date(born), date(day), age_between(born, day));
        }
    }
    println!("}}");
    println!("test \"competitions\" {{");
    for (i, competition) in [League, Cup, ContinentalClub, InternationalClub, InternationalNation,
                             Friendly, FriendlyCup, PreseasonTournament].into_iter().enumerate() {
        let f = Fixture { competition, ..Default::default() };
        println!("let f{i} = league__Fixture_default()");
        println!("f{i}.competition = FixtureCompetition.{:?}", f.competition);
        println!("assert league__Fixture_generates_match_report_news(f{i}) == {}", f.generates_match_report_news());
        println!("assert league__Fixture_counts_for_league_standings(f{i}) == {}", f.counts_for_league_standings());
        println!("assert league__FixtureCompetition_is_competitive(f{i}.competition) == {}", f.competition.is_competitive());
        println!("assert league__Fixture_is_competitive(f{i}) == {}", f.is_competitive());
    }
    println!("}}");
    println!("test \"nested enum equality\" {{");
    let mut contracts = Vec::new();
    let mut moods = Vec::new();
    for i in 0..4 {
        let mut c = ContractRenewalState::default();
        let mut m = PlayerMoraleCore::default();
        println!("let c{i} = player__ContractRenewalState_default()");
        println!("let m{i} = player__PlayerMoraleCore_default()");
        if i > 0 {
            let day = if i == 3 { "2027-07-01" } else { "2026-06-30" };
            c.exit_intent = Some(ContractExitIntent::LetExpire { set_on: day.into(), reason: None });
            m.pending_promise = Some(PlayerPromise { matches_remaining: i, ..Default::default() });
            println!("c{i}.exit_intent = .Some(ContractExitIntent.LetExpire {{ set_on: {day:?}, reason: .None }})");
            println!("m{i}.pending_promise = .Some(PlayerPromise {{ kind: .PlayingTime, matches_remaining: {i} }})");
        }
        contracts.push(c);
        moods.push(m);
    }
    for i in 0..4 {
        for j in 0..4 {
            println!("assert player__ContractRenewalState_eq_derived(c{i}, c{j}) == {}", contracts[i] == contracts[j]);
            println!("assert player__PlayerMoraleCore_eq_derived(m{i}, m{j}) == {}", moods[i] == moods[j]);
        }
    }
    println!("}}");
    println!("test \"generic movement constructor\" {{");
    let entry = PlayerMovementEntry::new("2026-07-01".to_owned(), PlayerMovementKind::LoanStart);
    println!("let entry = player__PlayerMovementEntry_new<str>(\"2026-07-01\", .LoanStart)");
    println!("assert entry.date == {:?}", entry.date);
    println!("assert player__PlayerMovementKind_changes_where_he_plays(entry.kind) == {}", entry.kind.changes_where_he_plays());
    println!("}}");
}
'''


@unittest.skipUnless(CHECKOUT, "requires BA_OPENFOOTMANAGER_CHECKOUT")
class OpenFootManagerDomain(unittest.TestCase):
    def test_domain(self):
        domain = Path(CHECKOUT).resolve() / "src-tauri/crates/domain"
        env = dict(os.environ, RUSTUP_TOOLCHAIN=TOOLCHAIN, BLOOD_NO_VERDICT_CACHE="1")
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            port = root / "port"
            subprocess.run(
                [sys.executable, SKILL / "scripts/ba.py", "translate", domain / "Cargo.toml", port, "--rustc"],
                env=env, check=True, stdout=subprocess.DEVNULL,
            )
            (root / "src").mkdir()
            (root / "src/main.rs").write_text(ORACLE)
            shutil.copy(domain.parents[1] / "Cargo.lock", root / "Cargo.lock")
            (root / "Cargo.toml").write_text(f"""
[package]
name = "domain-oracle"
version = "0.1.0"
edition = "2024"
[dependencies]
domain = {{ path = {json.dumps(str(domain))} }}
chrono = {{ version = "=0.4.45", default-features = false }}
""")
            oracle = subprocess.check_output(["cargo", "run", "--quiet"], cwd=root, env=env, text=True)
            self.assertEqual(oracle.count("assert "), 84)
            (port / "domain_test.blood").write_text(oracle)
            subprocess.run(
                ["blood", "--db", root / "check-db", "check", "--all-errors"],
                cwd=port, env=env, check=True,
            )
            result = subprocess.run(
                ["blood", "--db", root / "test-db", "test", "--engine", "native", "domain_test.blood"],
                cwd=port, env=env, text=True, capture_output=True,
            )
            output = result.stdout + result.stderr
            self.assertEqual(result.returncode, 0, output)
            self.assertIn("picked=4 executed=4 passed=4 failed=0 skipped=0 refused=0", output, output)

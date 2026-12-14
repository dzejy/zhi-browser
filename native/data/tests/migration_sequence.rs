//! Reproducible state transitions on generated 4.0 data. The source directory
//! and the user-data directory of 5.0 are always separate temporary fixtures.
use serde_json::json;
use std::{collections::BTreeSet, fs, path::Path, time::Instant};
use tempfile::tempdir;
use zhi_data::{Error, ImportPlan, Kind, Record, Result, Scope, Store};

const SCOPES: [Scope; 3] = [
    Scope {
        workspace: 101,
        environment: 17,
    },
    Scope {
        workspace: 102,
        environment: 17,
    },
    Scope {
        workspace: 101,
        environment: 18,
    },
];

fn title(i: usize) -> String {
    format!("来源编号{i:05}终")
}

fn fixture(source: &Path, n: usize) -> Result<Vec<u8>> {
    let notes = (0..n)
        .map(|i| {
            json!({
                "id": format!("synthetic-{i}"),
                "title": title(i),
                "content": format!("离线材料 {i}\n第二段"),
                "updatedAt": 1_700_000_000_000i64 + i as i64,
            })
        })
        .collect::<Vec<_>>();
    let bytes = serde_json::to_vec(&notes)?;
    fs::write(source.join("quick-notes.json"), &bytes)?;
    Ok(bytes)
}

#[test]
fn ten_thousand_record_legacy_batch_reopens_and_undoes_without_touching_originals() -> Result<()> {
    const N: usize = 10_013;
    let source = tempdir()?;
    let dest = tempdir()?;
    let original = fixture(source.path(), N)?;
    let s = SCOPES[0];
    let mut db = Store::open(dest.path())?;
    let start = Instant::now();
    let plan = ImportPlan::preview(source.path())?;
    assert_eq!(plan.records().len(), N);
    let mut selected = (0..N).rev().collect::<Vec<_>>();
    selected.extend([0, 51, 63]);
    let review = db.review_import(s, &plan, &selected)?;
    assert_eq!(review.selected, N);
    assert_eq!(review.eligible, N);
    let first = db.import_approved(s, &plan, &selected, &review)?;
    assert_eq!(first.inserted, N);
    assert_eq!(first.seal, review.seal);
    let elapsed = start.elapsed();
    drop(db);
    let mut db = Store::open(dest.path())?;
    assert_eq!(db.totals(s)?.notes, N);
    assert_eq!(db.import_batches(s)?[0].count, N);
    let mut last = 0;
    for i in [0, 1, 512, 6_231, N - 1] {
        let mut found = db.search(s, Some(Kind::Note), &title(i), 2)?;
        assert_eq!(found.len(), 1);
        let row = found.pop().unwrap();
        assert!(row.id > last);
        assert_eq!(row.position, i as i64);
        assert_eq!(row.updated_ms, 1_700_000_000_000i64 + i as i64);
        assert_eq!(row.body, plan.records()[i].body);
        assert!(db.get(SCOPES[1], row.id)?.is_none());
        last = row.id;
    }
    let second = db.import(s, &plan, &selected)?;
    assert_eq!(
        (second.inserted, second.duplicates, second.different),
        (0, N, 0)
    );
    assert!(db.undo_import_detailed(SCOPES[2], &first.batch).is_err());
    let removed = db.undo_import_detailed(s, &first.batch)?;
    assert_eq!(removed.len(), N);
    assert_eq!(removed.last(), Some(&last));
    assert_eq!(db.totals(s)?.records, 0);
    assert_eq!(db.review_import(s, &plan, &selected)?.eligible, N);
    assert_eq!(fs::read(source.path().join("quick-notes.json"))?, original);
    println!(
        "legacy rows={N} preview-through-commit={elapsed:?} repeated={} removed={}",
        second.duplicates,
        removed.len()
    );
    Ok(())
}

#[derive(Clone, Default)]
enum Item {
    #[default]
    Empty,
    Saved {
        batch: String,
        row: Box<Record>,
    },
    Removed,
}

// Fixed-seed xorshift64 supplies repeatable operation order and selections.
fn pick(seed: &mut u64, n: usize) -> usize {
    *seed ^= *seed << 13;
    *seed ^= *seed >> 7;
    *seed ^= *seed << 17;
    (*seed % n as u64) as usize
}

#[test]
fn mixed_import_edit_remove_reopen_sequences_preserve_scope_and_revocation() -> Result<()> {
    const N: usize = 31;
    const STEPS: usize = 384;
    const SEED: u64 = 0x5a48_4935_2026_1213;
    let source = tempdir()?;
    let dest = tempdir()?;
    let original = fixture(source.path(), N)?;
    let plan = ImportPlan::preview(source.path())?;
    let mut db = Store::open(dest.path())?;
    let mut seed = SEED;
    let mut all = vec![vec![Item::default(); N]; SCOPES.len()];
    let mut reopens = 0;
    for step in 0..STEPS {
        let owner = pick(&mut seed, SCOPES.len());
        let scope = SCOPES[owner];
        let foreign = SCOPES[(owner + 1) % SCOPES.len()];
        let index = pick(&mut seed, N);
        let state = &mut all[owner];
        let current = state[index].clone();
        match pick(&mut seed, 12) {
            0..=4 => {
                let pick_list = (0..7).map(|_| pick(&mut seed, N)).collect::<Vec<_>>();
                let unique = pick_list.iter().copied().collect::<BTreeSet<_>>();
                let eligible = unique
                    .iter()
                    .filter(|&&i| matches!(state[i], Item::Empty))
                    .count();
                let removed = unique
                    .iter()
                    .filter(|&&i| matches!(state[i], Item::Removed))
                    .count();
                let changed = unique
                    .iter()
                    .filter(|&&i| matches!(&state[i], Item::Saved {row,..} if row.version > 1))
                    .count();
                let review = db.review_import(scope, &plan, &pick_list)?;
                assert_eq!(
                    (review.eligible, review.removed, review.different),
                    (eligible, removed, changed),
                    "step {step}"
                );
                assert_eq!(review.duplicates, unique.len() - eligible - removed);
                assert!(matches!(
                    db.import_approved(foreign, &plan, &pick_list, &review),
                    Err(Error::Changed)
                ));
                let report = db.import_approved(scope, &plan, &pick_list, &review)?;
                assert_eq!(report.inserted, eligible, "step {step}");
                for i in unique {
                    if matches!(state[i], Item::Empty) {
                        let found = db.search(scope, Some(Kind::Note), &title(i), 2)?;
                        assert_eq!(found.len(), 1);
                        assert_eq!(found[0].body, plan.records()[i].body);
                        state[i] = Item::Saved {
                            batch: report.batch.clone(),
                            row: Box::new(found[0].clone()),
                        };
                    }
                }
            }
            5..=6 => {
                if let Item::Saved { batch, row } = current {
                    let edited = db.save(&Record {
                        body: format!("修改于第 {step} 步"),
                        ..row.as_ref().clone()
                    })?;
                    assert!(matches!(db.save(&row), Err(Error::Conflict)));
                    assert_eq!(edited.version, row.version + 1);
                    state[index] = Item::Saved {
                        batch,
                        row: Box::new(edited),
                    };
                }
            }
            7 => {
                if let Item::Saved { row, .. } = current {
                    assert!(db.delete(foreign, row.id, row.version).is_err());
                    db.delete(scope, row.id, row.version)?;
                    assert!(db.save(&row).is_err());
                    state[index] = Item::Removed;
                }
            }
            8..=9 => {
                if let Item::Saved { batch, .. } = current {
                    let members = state
                        .iter()
                        .enumerate()
                        .filter_map(|(i, item)| match item {
                            Item::Saved { batch: key, row } if key == &batch => {
                                Some((i, row.id, row.version))
                            }
                            _ => None,
                        })
                        .collect::<Vec<_>>();
                    if members.iter().any(|&(_, _, version)| version != 1) {
                        assert!(matches!(
                            db.undo_import_detailed(scope, &batch),
                            Err(Error::Conflict)
                        ));
                    } else {
                        let ids = db.undo_import_detailed(scope, &batch)?;
                        assert_eq!(
                            ids,
                            members.iter().map(|&(_, id, _)| id).collect::<Vec<_>>()
                        );
                        for (i, _, _) in members {
                            state[i] = Item::Empty;
                        }
                    }
                }
            }
            10 => {
                drop(db);
                db = Store::open(dest.path())?;
                reopens += 1;
            }
            _ => db.rebuild_index()?,
        }
        let count = state
            .iter()
            .filter(|v| matches!(v, Item::Saved { .. }))
            .count();
        assert_eq!(db.totals(scope)?.notes, count, "step {step}");
        let hits = db.search(scope, Some(Kind::Note), &title(index), 2)?;
        if let Item::Saved { row, .. } = &state[index] {
            assert_eq!(
                hits.as_slice(),
                std::slice::from_ref(row.as_ref()),
                "step {step}"
            );
            assert!(db.get(foreign, row.id)?.is_none());
        } else {
            assert!(hits.is_empty(), "step {step}");
        }
    }
    db.rebuild_index()?;
    for (owner, state) in all.iter().enumerate() {
        for (index, item) in state.iter().enumerate() {
            let found = db.search(SCOPES[owner], Some(Kind::Note), &title(index), 2)?;
            if let Item::Saved { row, .. } = item {
                assert_eq!(found.as_slice(), std::slice::from_ref(row.as_ref()));
            } else {
                assert!(found.is_empty());
            }
        }
    }
    assert_eq!(fs::read(source.path().join("quick-notes.json"))?, original);
    println!(
        "legacy sequence seed={SEED:#x} steps={STEPS} reopens={reopens} scopes={}",
        all.len()
    );
    Ok(())
}

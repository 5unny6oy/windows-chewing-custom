// SPDX-License-Identifier: GPL-3.0-or-later
use std::{collections::HashSet, fs, io::{Read, Write}, path::Path};
use std::os::windows::fs::OpenOptionsExt;
use anyhow::Result;

// Only upgrade an earlier, unmodified subset. Never change a divergent v4 dictionary.
pub fn refresh(base: &Path) -> Result<bool> {
    let csv = base.join("v4/user_dict.csv");
    let legacy = base.join("chewing.dat");
    let deleted = base.join("chewing-deleted.dat");
    let backup = base.join("v4/user_dict.csv.before-D2-764");
    if !csv.is_file() || !legacy.is_file() || !deleted.is_file() || backup.exists()
        || legacy.metadata()?.modified()? <= csv.metadata()?.modified()? { return Ok(false); }
    let stage = base.join("v4/d2-764-staging");
    fs::create_dir(&stage)?;
    let result = (|| -> Result<bool> {
        let mut old = String::new();
        // Allow readers and rename, deny simultaneous writers.
        let mut guard = fs::OpenOptions::new().read(true).share_mode(1 | 4).open(&csv)?;
        guard.read_to_string(&mut old)?;
        fs::copy(&legacy,stage.join("chewing.dat"))?;
        fs::copy(&deleted,stage.join("chewing-deleted.dat"))?;
        chewing::user::migrate_v3_to_v4(&stage)?;
        let candidate = stage.join("v4/user_dict.csv");
        let new = fs::read_to_string(&candidate)?;
        let rows: HashSet<_> = new.lines().collect();
        let prior: HashSet<_> = old.lines().collect();
        if prior.is_empty() || prior.len()!=old.lines().count() || rows.len()!=new.lines().count()
            || prior.len()>=rows.len() || !prior.is_subset(&rows) { return Ok(false); }
        let mut copy = fs::File::create_new(&backup)?;
        copy.write_all(old.as_bytes())?;
        copy.sync_all()?;
        fs::rename(candidate, csv)?;
        Ok(true)
    })();
    for name in ["chewing.dat","chewing-deleted.dat","v4/user_dict.csv"] {
        let _ = fs::remove_file(stage.join(name));
    }
    let _ = fs::remove_dir(stage.join("v4"));
    let _ = fs::remove_dir(stage);
    result
}

// SPDX-FileCopyrightText: 2025-2026 Chewing Project Authors
//
// SPDX-License-Identifier: GPL-3.0-or-later

use std::fs;

use chewing::SearchPath;
use chewing_tip_core::config::Config;
use scoped_error::{Error, ErrorExt, expect_error};

#[tauri::command]
pub(crate) fn import_config(path: String) -> Result<Config, String> {
    fn inner(path: &str) -> Result<Config, Error> {
        expect_error("無法讀取設定檔", || {
            let content = fs::read_to_string(path)?;
            let cfg: Config = toml::from_str(&content)?;
            Ok(cfg)
        })
    }
    inner(&path).map_err(|e| e.report().to_string())
}

#[tauri::command]
pub(crate) fn export_config(path: String, config: Config) -> Result<(), String> {
    fn inner(path: &str, config: &Config) -> Result<(), Error> {
        expect_error("無法匯出設定檔", || {
            let content = toml::to_string_pretty(config)?;
            fs::write(path, &content)?;
            Ok(())
        })
    }
    inner(&path, &config).map_err(|e| e.report().to_string())
}

#[tauri::command]
pub(crate) fn reset_config() -> Result<Config, String> {
    fn inner() -> Result<Config, Error> {
        expect_error("無法讀取設定檔", || {
            let mut cfg = Config::default();
            let sp = SearchPath::from_env();
            if let Some(path) = sp.find_file("symbols.dat") {
                cfg.symbols_dat = fs::read_to_string(path)?.into();
            }

            if let Some(path) = sp.find_file("swkb.dat") {
                cfg.swkb_dat = fs::read_to_string(path)?.into();
            }

            Ok(cfg)
        })
    }

    inner().map_err(|e| e.report().to_string())
}

#[tauri::command]
pub(crate) fn load_config() -> Result<Config, String> {
    fn inner() -> Result<Config, Error> {
        expect_error("無法讀取設定檔", || {
            let mut cfg = Config::from_reg()?;
            let sp = SearchPath::from_env();

            if let Some(path) = sp.find_user_file("symbols.dat") {
                cfg.symbols_dat = fs::read_to_string(path)?.into();
            } else if let Some(path) = sp.find_file("symbols.dat") {
                cfg.symbols_dat = fs::read_to_string(path)?.into();
            }

            if let Some(path) = sp.find_user_file("swkb.dat") {
                cfg.swkb_dat = fs::read_to_string(path)?.into();
            } else if let Some(path) = sp.find_file("swkb.dat") {
                cfg.swkb_dat = fs::read_to_string(path)?.into();
            }

            Ok(cfg)
        })
    }

    inner().map_err(|e| e.report().to_string())
}

#[tauri::command]
pub fn save_config(config: Config) -> Result<(), String> {
    fn inner(config: &Config) -> Result<(), Error> {
        expect_error("無法儲存設定", || {
            config.save_reg();

            let sp = SearchPath::from_env();

            let sys_symbols_dat = sp
                .find_file("symbols.dat")
                .and_then(|path| Some(fs::read_to_string(path).ok()?))
                .unwrap_or_default();
            if config.symbols_dat != sys_symbols_dat {
                let user_symbols_dat_path = sp
                    .user_file_path("symbols.dat")
                    .ok_or_else(|| Error::new("無法開啟使用者檔案夾"))?;
                fs::create_dir_all(user_symbols_dat_path.parent().unwrap())?;
                fs::write(user_symbols_dat_path, &config.symbols_dat)?;
            }

            let sys_swkb_dat = sp
                .find_file("swkb.dat")
                .and_then(|path| Some(fs::read_to_string(path).ok()?))
                .unwrap_or_default();
            if config.swkb_dat != sys_swkb_dat {
                let user_swkb_dat_path = sp
                    .user_file_path("swkb.dat")
                    .ok_or_else(|| Error::new("無法開啟使用者檔案夾"))?;
                fs::create_dir_all(user_swkb_dat_path.parent().unwrap())?;
                fs::write(user_swkb_dat_path, &config.swkb_dat)?;
            }

            Ok(())
        })
    }

    inner(&config).map_err(|e| e.report().to_string())
}

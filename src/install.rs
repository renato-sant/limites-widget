//! Autoinstalação por usuário (sem administrador): na primeira execução fora da
//! pasta de instalação, oferece copiar o .exe para %LOCALAPPDATA%\Programs\LimitesWidget,
//! pergunta se deve iniciar com o Windows e abre a cópia instalada.

use crate::popup::{self, Item};
use crate::store;
use std::path::{Path, PathBuf};
use std::time::Duration;
use windows::core::w;
use windows::Win32::Foundation::*;
use windows::Win32::System::Threading::{OpenProcess, WaitForSingleObject, PROCESS_SYNCHRONIZE};
use windows::Win32::UI::WindowsAndMessaging::*;

const EXE: &str = "limites-widget.exe";
const ID_INSTALL: usize = 1;
const ID_SKIP: usize = 2;
const ID_AUTOSTART: usize = 3;

pub fn install_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA").map(|d| PathBuf::from(d).join("Programs").join("LimitesWidget"))
}

fn same_path(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// Devolve true se este processo deve encerrar (a cópia instalada foi aberta).
pub fn maybe_install(cfg: &mut store::Config) -> bool {
    // Builds de debug e execuções com LIMITES_NO_INSTALL nunca se instalam.
    if cfg!(debug_assertions) || std::env::var_os("LIMITES_NO_INSTALL").is_some() {
        return false;
    }
    let (Ok(exe), Some(dir)) = (std::env::current_exe(), install_dir()) else { return false };
    let target = dir.join(EXE);
    if same_path(&exe, &target) {
        return false;
    }
    let already = target.exists();
    if !already && !cfg.ask_install {
        return false;
    }

    let auto_now = store::autostart_enabled();
    let items = if already {
        vec![
            Item::Title("Atualizar o Limites".into()),
            Item::Text("Já existe uma versão instalada em:".into()),
            Item::Text(dir.display().to_string()),
            Item::Sep,
            Item::Toggle { id: ID_AUTOSTART, label: "Iniciar com o Windows".into(), hint: None, on: auto_now || !cfg.ask_install, color: popup::ACCENT },
            Item::Buttons(vec![(ID_SKIP, "Agora não".into(), false), (ID_INSTALL, "Atualizar".into(), true)]),
        ]
    } else {
        vec![
            Item::Title("Bem-vindo ao Limites".into()),
            Item::Text("Instalar só para o seu usuário, sem administrador, em:".into()),
            Item::Text(dir.display().to_string()),
            Item::Text("Depois disso você pode apagar este arquivo.".into()),
            Item::Sep,
            Item::Toggle {
                id: ID_AUTOSTART,
                label: "Iniciar com o Windows".into(),
                hint: Some("o widget aparece sozinho ao ligar o PC".into()),
                on: true,
                color: popup::ACCENT,
            },
            Item::Buttons(vec![(ID_SKIP, "Agora não".into(), false), (ID_INSTALL, "Instalar".into(), true)]),
        ]
    };

    let (choice, toggles) = popup::modal(items);
    let autostart = toggles.iter().find(|(id, _)| *id == ID_AUTOSTART).map(|t| t.1).unwrap_or(false);

    if choice != Some(ID_INSTALL) {
        if !already {
            cfg.ask_install = false;
            store::save(cfg);
            // Rodando de onde está: respeita a escolha de iniciar com o Windows.
            if choice == Some(ID_SKIP) {
                store::set_autostart_path(autostart.then_some(exe.as_path()));
            }
        }
        return false;
    }

    close_running_instance();
    let ok = std::fs::create_dir_all(&dir).is_ok() && copy_with_retry(&exe, &target);
    if !ok {
        popup::modal(vec![
            Item::Title("Não foi possível instalar".into()),
            Item::Text(format!("Falha ao copiar para {}", target.display())),
            Item::Buttons(vec![(ID_SKIP, "OK".into(), true)]),
        ]);
        return false;
    }
    cfg.ask_install = false;
    store::save(cfg);
    store::set_autostart_path(autostart.then_some(target.as_path()));
    crate::release_single_instance();
    std::process::Command::new(&target).spawn().is_ok()
}

fn copy_with_retry(from: &Path, to: &Path) -> bool {
    for _ in 0..10 {
        if std::fs::copy(from, to).is_ok() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    false
}

/// Fecha a instância que estiver rodando (para poder substituir o .exe).
fn close_running_instance() {
    unsafe {
        let Ok(hwnd) = FindWindowW(w!("LimitesWidget"), None) else { return };
        if hwnd.0.is_null() {
            return;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
        let process = OpenProcess(PROCESS_SYNCHRONIZE, false, pid).ok();
        let _ = PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0));
        if let Some(h) = process {
            WaitForSingleObject(h, 5000);
            let _ = CloseHandle(h);
        }
    }
}

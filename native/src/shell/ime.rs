//! Optional, metrics-only native input diagnostics for disposable QA runs.
//! No input text, composition strings or candidates leave the editor.
use super::*;
use serde_json::{Value, json};
use windows_sys::Win32::UI::Input::{Ime::*, KeyboardAndMouse::GetKeyboardLayout};

pub fn sample(s: &Shell, w: &Window, focused: Option<Field>, cx: &g::App) -> Value {
    let handle = hwnd(w) as *mut std::ffi::c_void;
    if handle.is_null() {
        return Value::Null;
    }
    let editor = focused
        .and_then(|f| s.edits.get(&f))
        .map(|e| e.read(cx))
        .filter(|e| !e.masked);
    let chars = editor.map(|e| e.value().chars().count());
    let han = editor.map(|e| {
        e.value()
            .chars()
            .filter(|c| matches!(*c, '\u{3400}'..='\u{9fff}'))
            .count()
    });
    let composing = editor.is_some_and(|e| e.composing());
    let live = editor.map(|e| e.stats());
    // SAFETY: Called only on the thread owning this shell's live window.
    // Query geometry and counts, release the matching HIMC on this thread.
    unsafe {
        let locale = (GetKeyboardLayout(0) as usize) & 0xffff;
        let im = ImmGetContext(handle);
        if im.is_null() {
            return json!({"locale":locale,"context":false,"chars":chars,"han":han,"composing":composing,"live":live});
        }
        let open = ImmGetOpenStatus(im) != 0;
        let mut kind = 0;
        let mut sentence = 0;
        let known = ImmGetConversionStatus(im, &mut kind, &mut sentence) != 0;
        let mut form = CANDIDATEFORM::default();
        let valid = ImmGetCandidateWindow(im, 0, &mut form) != 0;
        let mut lists = 0;
        let _ = ImmGetCandidateListCountW(im, &mut lists);
        let bytes = ImmGetCompositionStringW(im, GCS_COMPSTR, std::ptr::null_mut(), 0);
        let _ = ImmReleaseContext(handle, im);
        json!({"locale":locale,"context":true,"chars":chars,"han":han,"composing":composing,"live":live,"open":open,
            "conversion":known.then_some(kind),"candidate_lists":lists,"composition_bytes":bytes,
            "candidate_position":valid.then_some([form.ptCurrentPos.x,form.ptCurrentPos.y]),"position_type":form.dwStyle})
    }
}

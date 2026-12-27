use std::fs;
use std::path::Path;
use std::ptr;

const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;

#[repr(C)]
struct DataBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[link(name = "crypt32")]
extern "system" {
    fn CryptProtectData(
        p_data_in: *const DataBlob,
        sz_data_descr: *const u16,
        p_optional_entropy: *const DataBlob,
        pv_reserved: *mut std::ffi::c_void,
        p_prompt_struct: *mut std::ffi::c_void,
        dw_flags: u32,
        p_data_out: *mut DataBlob,
    ) -> i32;

    fn CryptUnprotectData(
        p_data_in: *const DataBlob,
        ppsz_data_descr: *mut *mut u16,
        p_optional_entropy: *const DataBlob,
        pv_reserved: *mut std::ffi::c_void,
        p_prompt_struct: *mut std::ffi::c_void,
        dw_flags: u32,
        p_data_out: *mut DataBlob,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn LocalFree(hmem: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
}

pub fn protect_bytes(plain: &[u8]) -> Result<Vec<u8>, String> {
    if plain.is_empty() {
        return Ok(Vec::new());
    }
    let in_blob = DataBlob {
        cb_data: plain.len() as u32,
        pb_data: plain.as_ptr() as *mut u8,
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptProtectData(
            &in_blob,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        return Err("DPAPI CryptProtectData failed".to_string());
    }
    let res = unsafe {
        let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize);
        let v = slice.to_vec();
        LocalFree(out_blob.pb_data as *mut std::ffi::c_void);
        v
    };
    Ok(res)
}

pub fn unprotect_bytes(cipher: &[u8]) -> Result<Vec<u8>, String> {
    if cipher.is_empty() {
        return Ok(Vec::new());
    }
    let in_blob = DataBlob {
        cb_data: cipher.len() as u32,
        pb_data: cipher.as_ptr() as *mut u8,
    };
    let mut out_blob = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let ok = unsafe {
        CryptUnprotectData(
            &in_blob,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null_mut(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out_blob,
        )
    };
    if ok == 0 || out_blob.pb_data.is_null() {
        return Err("DPAPI CryptUnprotectData failed".to_string());
    }
    let res = unsafe {
        let slice = std::slice::from_raw_parts(out_blob.pb_data, out_blob.cb_data as usize);
        let v = slice.to_vec();
        // Zeroize temporary DPAPI buffer before LocalFree
        for b in std::slice::from_raw_parts_mut(out_blob.pb_data, out_blob.cb_data as usize) {
            *b = 0;
        }
        LocalFree(out_blob.pb_data as *mut std::ffi::c_void);
        v
    };
    Ok(res)
}

pub fn save_secret_to_file(path: &Path, secret: &str) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let trimmed = secret.trim();
    if trimmed.is_empty() {
        if path.exists() {
            let _ = fs::remove_file(path);
        }
        return Ok(());
    }
    let enc = protect_bytes(trimmed.as_bytes())?;
    fs::write(path, &enc).map_err(|e| format!("Write DPAPI file failed: {}", e))
}

pub fn load_secret_from_file(path: &Path) -> Result<Option<String>, String> {
    if !path.exists() {
        return Ok(None);
    }
    let bytes = fs::read(path).map_err(|e| format!("Read DPAPI file failed: {}", e))?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let plain = unprotect_bytes(&bytes)?;
    let s = String::from_utf8(plain).map_err(|_| "DPAPI decrypted secret is not UTF-8".to_string())?;
    let trimmed = s.trim().to_string();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed))
    }
}

pub fn has_saved_secret(path: &Path) -> bool {
    path.exists() && fs::metadata(path).map(|m| m.len() > 0).unwrap_or(false)
}

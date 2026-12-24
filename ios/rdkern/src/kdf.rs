//! Argon2id for the app (Vaultwarden's master key); iOS brings no function for it.

/// Writes 32 bytes to `out`. False: the values don't fit the method.
///
/// # Safety
/// `password` and `salt` point to that many bytes, `out` to 32.
#[no_mangle]
pub unsafe extern "C" fn rdk_argon2id(password: *const u8, password_len: usize, salt: *const u8, salt_len: usize, memory_kib: u32, rounds: u32, lanes: u32, out: *mut u8) -> bool {
    if password.is_null() || salt.is_null() || out.is_null() {
        return false;
    }
    let (password, salt) = unsafe { (std::slice::from_raw_parts(password, password_len), std::slice::from_raw_parts(salt, salt_len)) };
    let Ok(params) = argon2::Params::new(memory_kib, rounds, lanes, Some(32)) else { return false };
    let mut key = [0u8; 32];
    let made = argon2::Argon2::new(argon2::Algorithm::Argon2id, argon2::Version::V0x13, params).hash_password_into(password, salt, &mut key).is_ok();
    if made {
        unsafe { std::ptr::copy_nonoverlapping(key.as_ptr(), out, 32) };
    }
    made
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_test_value_of_bitwarden() {
        // Bitwarden's own test value for the salt "test_key" (its SHA-256 is the salt).
        let salt = [0x92, 0x48, 0x8e, 0x1e, 0x3e, 0xee, 0xcd, 0xf9, 0x9f, 0x3e, 0xd2, 0xce, 0x59, 0x23, 0x3e, 0xfb, 0x4b, 0x4f, 0xb6, 0x12, 0xd5, 0x65, 0x5c, 0x0c, 0xe9, 0xea, 0x52, 0xb5, 0xa5, 0x02, 0xe6, 0x55];
        let password = b"67t9b5g67$%Dh89n";
        let mut out = [0u8; 32];
        assert!(unsafe { super::rdk_argon2id(password.as_ptr(), password.len(), salt.as_ptr(), 32, 32 * 1024, 4, 2, out.as_mut_ptr()) });
        assert_eq!(out[..8], [207, 240, 225, 177, 162, 19, 163, 76]);
        assert!(!unsafe { super::rdk_argon2id(password.as_ptr(), password.len(), salt.as_ptr(), 32, 0, 0, 0, out.as_mut_ptr()) });
    }
}

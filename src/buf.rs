//! Fixed-capacity stack-allocated byte buffer replacing `core::fmt` and heap `String` building.

/// Error returned when an append operation would exceed a [`StackBuf`]'s capacity.
#[derive(Clone, Copy, PartialEq, Eq)]
#[cfg_attr(test, derive(Debug))]
pub struct BufOverflow;

/// A fixed-capacity byte buffer stored inline on the stack.
///
/// Designed to eliminate `core::fmt` (`format!`, `write!`) and heap allocations
/// in hot paths while keeping the release binary under 100 KB.
#[derive(Clone, Copy)]
pub struct StackBuf<const N: usize> {
    buf: [u8; N],
    len: usize,
}

impl<const N: usize> StackBuf<N> {
    /// Creates an empty stack buffer.
    #[must_use]
    pub const fn new() -> Self {
        Self {
            buf: [0u8; N],
            len: 0,
        }
    }

    /// Creates a stack buffer initialized from a string slice.
    pub fn from_str_checked(s: &str) -> Result<Self, BufOverflow> {
        let mut out = Self::new();
        out.push_str(s)?;
        Ok(out)
    }

    /// Returns the number of bytes currently written.
    #[allow(dead_code)] // Used in Phase 2+ FFI buffer length queries
    #[must_use]
    pub const fn len(&self) -> usize {
        self.len
    }

    /// Returns `true` if no bytes have been written.
    #[must_use]
    pub const fn is_empty(&self) -> bool {
        self.len == 0
    }

    /// Returns the maximum capacity in bytes.
    #[allow(dead_code)] // Used by callers inspecting buffer headroom in Phase 2+
    #[must_use]
    pub const fn capacity(&self) -> usize {
        N
    }

    /// Returns the number of free bytes remaining.
    #[allow(dead_code)] // Used by tests and Phase 2+ buffer inspection
    #[must_use]
    pub const fn remaining(&self) -> usize {
        N - self.len
    }

    /// Resets the buffer length to zero without zeroing backing memory.
    pub fn clear(&mut self) {
        self.len = 0;
    }

    /// Truncates the buffer to `new_len` bytes if `new_len < self.len`.
    #[allow(dead_code)] // Used in Phase 2+ path/URL trimming
    pub fn truncate(&mut self, new_len: usize) {
        if new_len < self.len {
            self.len = new_len;
        }
    }

    /// Returns the written bytes as a slice.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    /// Returns the written bytes as a `&str` if valid UTF-8, or `""` otherwise.
    #[inline]
    #[must_use]
    pub fn as_str(&self) -> &str {
        bytes_as_str(self.as_bytes())
    }

    /// Appends a single byte.
    #[inline]
    pub fn push_byte(&mut self, byte: u8) -> Result<(), BufOverflow> {
        push_byte_slice(&mut self.buf, &mut self.len, byte)
    }

    /// Appends a raw byte slice.
    #[inline]
    pub fn push_bytes(&mut self, bytes: &[u8]) -> Result<(), BufOverflow> {
        push_bytes_slice(&mut self.buf, &mut self.len, bytes)
    }

    /// Appends a UTF-8 string slice.
    #[inline]
    pub fn push_str(&mut self, s: &str) -> Result<(), BufOverflow> {
        push_bytes_slice(&mut self.buf, &mut self.len, s.as_bytes())
    }

    /// Appends a trailing NUL byte (`0x00`) for C FFI interop.
    #[allow(dead_code)] // Used in Phase 2+ C/Win32 FFI calls
    #[inline]
    pub fn push_nul(&mut self) -> Result<(), BufOverflow> {
        push_byte_slice(&mut self.buf, &mut self.len, 0)
    }

    /// Appends `"true"` or `"false"`.
    #[inline]
    pub fn push_bool(&mut self, value: bool) -> Result<(), BufOverflow> {
        push_bytes_slice(
            &mut self.buf,
            &mut self.len,
            if value { b"true" } else { b"false" },
        )
    }

    /// Appends an unsigned 32-bit integer in base-10 ASCII without using `core::fmt`.
    #[inline]
    pub fn push_u32(&mut self, value: u32) -> Result<(), BufOverflow> {
        push_u64_slice(&mut self.buf, &mut self.len, u64::from(value))
    }

    /// Appends an unsigned 64-bit integer in base-10 ASCII without using `core::fmt`.
    #[inline]
    pub fn push_u64(&mut self, value: u64) -> Result<(), BufOverflow> {
        push_u64_slice(&mut self.buf, &mut self.len, value)
    }

    /// Appends a `u64` as exactly 16 lowercase hexadecimal ASCII characters.
    #[inline]
    pub fn push_hex_u64(&mut self, value: u64) -> Result<(), BufOverflow> {
        push_hex_u64_slice(&mut self.buf, &mut self.len, value)
    }
}

fn bytes_as_str(bytes: &[u8]) -> &str {
    match core::str::from_utf8(bytes) {
        Ok(s) => s,
        Err(_) => "",
    }
}

fn push_byte_slice(buf: &mut [u8], len: &mut usize, byte: u8) -> Result<(), BufOverflow> {
    if *len >= buf.len() {
        return Err(BufOverflow);
    }
    buf[*len] = byte;
    *len += 1;
    Ok(())
}

fn push_bytes_slice(buf: &mut [u8], len: &mut usize, bytes: &[u8]) -> Result<(), BufOverflow> {
    if bytes.len() > buf.len() - *len {
        return Err(BufOverflow);
    }
    let end = *len + bytes.len();
    buf[*len..end].copy_from_slice(bytes);
    *len = end;
    Ok(())
}

fn push_u64_slice(buf: &mut [u8], len: &mut usize, mut value: u64) -> Result<(), BufOverflow> {
    if value == 0 {
        return push_byte_slice(buf, len, b'0');
    }
    let mut digits = [0u8; 20];
    let mut idx = digits.len();
    while value > 0 {
        idx -= 1;
        digits[idx] = b'0' + (value % 10) as u8;
        value /= 10;
    }
    push_bytes_slice(buf, len, &digits[idx..])
}

fn push_hex_u64_slice(buf: &mut [u8], len: &mut usize, value: u64) -> Result<(), BufOverflow> {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    if buf.len() - *len < 16 {
        return Err(BufOverflow);
    }
    let mut out = [0u8; 16];
    let mut shift = 60u32;
    for slot in &mut out {
        let nibble = ((value >> shift) & 0x0F) as usize;
        *slot = HEX[nibble];
        shift = shift.saturating_sub(4);
    }
    push_bytes_slice(buf, len, &out)
}

impl<const N: usize> Default for StackBuf<N> {
    fn default() -> Self {
        Self::new()
    }
}

impl<const N: usize> PartialEq for StackBuf<N> {
    fn eq(&self, other: &Self) -> bool {
        self.as_bytes() == other.as_bytes()
    }
}

impl<const N: usize> Eq for StackBuf<N> {}

impl<const N: usize> AsRef<[u8]> for StackBuf<N> {
    fn as_ref(&self) -> &[u8] {
        self.as_bytes()
    }
}

#[cfg(test)]
impl<const N: usize> core::fmt::Debug for StackBuf<N> {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_tuple("StackBuf").field(&self.as_str()).finish()
    }
}

/// Parses an ASCII base-10 `u32` without pulling in `core::fmt` parse error formatting.
#[must_use]
pub fn parse_u32_ascii(bytes: &[u8]) -> Option<u32> {
    let val = parse_u64_ascii(bytes)?;
    u32::try_from(val).ok()
}

/// Parses an ASCII base-10 `u64` without pulling in `core::fmt` parse error formatting.
#[must_use]
pub fn parse_u64_ascii(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    let mut acc = 0u64;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        let digit = u64::from(b - b'0');
        acc = acc.checked_mul(10)?.checked_add(digit)?;
    }
    Some(acc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn push_str_and_numbers_without_allocation() {
        let mut buf = StackBuf::<64>::new();
        assert!(buf.is_empty());
        assert_eq!(buf.capacity(), 64);

        buf.push_str("page=").unwrap();
        buf.push_u32(42).unwrap();
        buf.push_str(",big=").unwrap();
        buf.push_u64(u64::MAX).unwrap();
        buf.push_str(",ok=").unwrap();
        buf.push_bool(true).unwrap();

        assert_eq!(buf.as_str(), "page=42,big=18446744073709551615,ok=true");
        assert_eq!(buf.len(), 40);
        assert_eq!(buf.remaining(), 24);
    }

    #[test]
    fn push_zero_and_hex() {
        let mut buf = StackBuf::<32>::new();
        buf.push_u64(0).unwrap();
        buf.push_byte(b':').unwrap();
        buf.push_hex_u64(0x0123_4567_89ab_cdef).unwrap();
        assert_eq!(buf.as_str(), "0:0123456789abcdef");
    }

    #[test]
    fn overflow_does_not_corrupt_buffer() {
        let mut buf = StackBuf::<4>::new();
        buf.push_str("ab").unwrap();
        assert_eq!(buf.push_str("cde"), Err(BufOverflow));
        assert_eq!(buf.as_str(), "ab");

        buf.push_str("cd").unwrap();
        assert_eq!(buf.push_byte(b'!'), Err(BufOverflow));
        assert_eq!(buf.as_str(), "abcd");
    }

    #[test]
    fn clear_truncate_and_nul() {
        let mut buf = StackBuf::<16>::from_str_checked("hello world").unwrap();
        buf.truncate(5);
        assert_eq!(buf.as_str(), "hello");
        buf.push_nul().unwrap();
        assert_eq!(buf.as_bytes(), b"hello\0");

        buf.clear();
        assert!(buf.is_empty());
        assert_eq!(buf.as_str(), "");
    }

    #[test]
    fn parse_u32_ascii_handles_bounds_and_invalid() {
        assert_eq!(parse_u32_ascii(b"0"), Some(0));
        assert_eq!(parse_u32_ascii(b"1920"), Some(1920));
        assert_eq!(parse_u32_ascii(b"4294967295"), Some(u32::MAX));
        assert_eq!(parse_u32_ascii(b"4294967296"), None);
        assert_eq!(parse_u32_ascii(b""), None);
        assert_eq!(parse_u32_ascii(b"-1"), None);
        assert_eq!(parse_u32_ascii(b"12a"), None);
    }
}

//! The pins of the Sway effect as a layer keeps them: the bytes of the
//! effect's "pins" data (plugins/sway/pin_data.h has the layout). Written by
//! the Pin tool and the Auto Pins button, read by the effect every frame --
//! from a project file, so whatever the bytes are, they are read safely.

/// The most pins a list keeps.
pub const MAX_PINS: usize = 512;
/// The most puppet keys a list keeps.
pub const MAX_KEYS: u32 = 65536;

/// Where a pin was dragged to at a moment of the layer, as an offset from
/// where it rests (sway::PinKey; laid out as WavySwayPinKey).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PinKey {
    pub seconds: f32,
    pub dx: f32,
    pub dy: f32,
    /// 1: holds until the next key, instead of going straight on.
    pub flags: u16,
}

/// A pin as kept: where it is (fractions of the layer's box), its strand, its keys in time order.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct StoredPin {
    pub x: f32,
    pub y: f32,
    pub strand: u16,
    pub flags: u16,
    pub keys: Vec<PinKey>,
}

fn u16_at(bytes: &[u8], at: usize) -> u16 {
    u16::from_le_bytes([bytes[at], bytes[at + 1]])
}
fn u32_at(bytes: &[u8], at: usize) -> u32 {
    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]])
}
fn f32_at(bytes: &[u8], at: usize) -> f32 {
    f32::from_bits(u32_at(bytes, at))
}

/// The bytes for `pins`: none at all for no pins.
pub fn encode(pins: &[StoredPin]) -> Vec<u8> {
    let mut bytes = Vec::new();
    if pins.is_empty() {
        return bytes;
    }
    let count = pins.len().min(MAX_PINS);
    bytes.extend_from_slice(b"WSWY");
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&12u16.to_le_bytes());
    bytes.extend_from_slice(&(count as u32).to_le_bytes());
    let mut key_count = 0u32;
    for pin in &pins[..count] {
        bytes.extend_from_slice(&pin.x.to_le_bytes());
        bytes.extend_from_slice(&pin.y.to_le_bytes());
        bytes.extend_from_slice(&pin.strand.to_le_bytes());
        bytes.extend_from_slice(&pin.flags.to_le_bytes());
        key_count = key_count.wrapping_add(pin.keys.len() as u32);
    }
    if key_count == 0 || key_count > MAX_KEYS {
        return bytes;
    }
    bytes.extend_from_slice(b"WPKY");
    bytes.extend_from_slice(&key_count.to_le_bytes());
    for (i, pin) in pins[..count].iter().enumerate() {
        for key in &pin.keys {
            bytes.extend_from_slice(&(i as u16).to_le_bytes());
            bytes.extend_from_slice(&key.flags.to_le_bytes());
            bytes.extend_from_slice(&key.seconds.to_le_bytes());
            bytes.extend_from_slice(&key.dx.to_le_bytes());
            bytes.extend_from_slice(&key.dy.to_le_bytes());
        }
    }
    bytes
}

/// How many bytes the pins themselves take, keys left out: what the mesh and
/// the strands hang on. 0 for anything that is not a list of pins.
pub fn pins_byte_length(bytes: &[u8]) -> i32 {
    if bytes.len() < 12 || &bytes[..4] != b"WSWY" {
        return 0;
    }
    let length = 12 + u64::from(u32_at(bytes, 8)) * u64::from(u16_at(bytes, 6));
    if length <= bytes.len() as u64 {
        length as i32
    } else {
        0
    }
}

/// Where a pin's keys put it at `seconds` of the layer: held before the first
/// key and after the last, straight on between two (or held, after a key that
/// holds). None for a pin without keys.
pub fn offset_at(keys: &[PinKey], seconds: f64) -> Option<(f32, f32)> {
    let (first, last) = (keys.first()?, keys.last()?);
    if seconds <= f64::from(first.seconds) {
        return Some((first.dx, first.dy));
    }
    if seconds >= f64::from(last.seconds) {
        return Some((last.dx, last.dy));
    }
    for i in 1..keys.len() {
        if seconds >= f64::from(keys[i].seconds) {
            continue;
        }
        let (a, b) = (&keys[i - 1], &keys[i]);
        if a.flags & 1 != 0 {
            return Some((a.dx, a.dy));
        }
        let t = (seconds - f64::from(a.seconds)) / 1e-9f64.max(f64::from(b.seconds) - f64::from(a.seconds));
        return Some(((f64::from(a.dx) + f64::from(b.dx - a.dx) * t) as f32, (f64::from(a.dy) + f64::from(b.dy - a.dy) * t) as f32));
    }
    Some((0.0, 0.0))
}

/// The pins in `bytes`, or none for anything that is not such a list. A
/// record longer than this version's is read as far as this version knows it;
/// keys that make no sense are passed over, never the pins with them.
pub fn decode(bytes: &[u8]) -> Option<Vec<StoredPin>> {
    if bytes.len() < 12 || &bytes[..4] != b"WSWY" {
        return None;
    }
    let (version, record, count) = (u16_at(bytes, 4), u16_at(bytes, 6), u32_at(bytes, 8));
    if version < 1 || record < 12 || count > MAX_PINS as u32 {
        return None;
    }
    let record = usize::from(record);
    if 12 + count as usize * record > bytes.len() {
        return None;
    }
    let mut pins = Vec::with_capacity(count as usize);
    for i in 0..count as usize {
        let at = 12 + i * record;
        let pin = StoredPin {
            x: f32_at(bytes, at),
            y: f32_at(bytes, at + 4),
            strand: u16_at(bytes, at + 8),
            flags: u16_at(bytes, at + 10),
            keys: Vec::new(),
        };
        if !pin.x.is_finite() || !pin.y.is_finite() {
            return None;
        }
        pins.push(pin);
    }
    let keys_at = 12 + count as usize * record;
    if bytes.len() >= keys_at + 8 && &bytes[keys_at..keys_at + 4] == b"WPKY" {
        let key_count = u32_at(bytes, keys_at + 4);
        if key_count <= MAX_KEYS && keys_at as u64 + 8 + u64::from(key_count) * 16 <= bytes.len() as u64 {
            for i in 0..key_count as usize {
                let at = keys_at + 8 + i * 16;
                let pin = usize::from(u16_at(bytes, at));
                let key = PinKey { flags: u16_at(bytes, at + 2), seconds: f32_at(bytes, at + 4), dx: f32_at(bytes, at + 8), dy: f32_at(bytes, at + 12) };
                if pin >= pins.len() || !key.seconds.is_finite() || !key.dx.is_finite() || !key.dy.is_finite() {
                    continue;
                }
                pins[pin].keys.push(key);
            }
            for pin in &mut pins {
                // Stable, as std::stable_sort: keys at the same moment keep their order.
                pin.keys.sort_by(|a, b| a.seconds.partial_cmp(&b.seconds).unwrap_or(std::cmp::Ordering::Equal));
            }
        }
    }
    Some(pins)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pins_and_keys_come_back_as_they_went() {
        let pins = vec![
            StoredPin { x: 0.25, y: 0.5, strand: 0, flags: 0, keys: vec![] },
            StoredPin {
                x: 0.75,
                y: 0.125,
                strand: 2,
                flags: 0,
                keys: vec![PinKey { seconds: 0.5, dx: 0.1, dy: -0.2, flags: 0 }, PinKey { seconds: 1.5, dx: 0.0, dy: 0.3, flags: 1 }],
            },
        ];
        let bytes = encode(&pins);
        assert_eq!(pins_byte_length(&bytes), 12 + 2 * 12);
        assert_eq!(decode(&bytes), Some(pins.clone()));
        let (dx, dy) = offset_at(&pins[1].keys, 1.0).unwrap();
        assert!((dx - 0.05).abs() < 1e-6 && (dy - 0.05).abs() < 1e-6, "{dx} {dy}");
        assert_eq!(offset_at(&pins[1].keys, 1.6), Some((0.0, 0.3)), "held after the last key");
        assert_eq!(offset_at(&pins[0].keys, 1.0), None);
        for n in 0..bytes.len() {
            let _ = decode(&bytes[..n]); // never past the end
        }
    }
}

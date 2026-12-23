//! The ids of the tools, machines and materials the Vault makes.
//!
//! Every one is a random GUID, never made from the record's name. SolidCraft and the Vault both add
//! records to the same files, and only a random id can't be given by both to two different ones.
//! For the same reason a record made again under a deleted one's name is another record, and
//! doesn't take over what was linked to the first.

/// The digits an id is written in, 5 bits each.
const DIGITS: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// A version 4 UUID from the operating system's random source, in SolidCraft's spelling
/// (`solidcraft_doc::ids::ObjectId::encode`): 26 base-32 digits.
pub fn new_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| format!("no random source for a new id: {e}"))?;
    let bits = u128::from_be_bytes(bytes);
    let bits = (bits & !(0xf << 76)) | (0x4 << 76);
    let bits = (bits & !(0x3 << 62)) | (0x2 << 62);
    Ok((0..26).rev().map(|i| char::from(DIGITS[(bits >> (5 * i)) as usize & 31])).collect())
}

/// Whether `id` is one [`new_id`] could have made: a version 4 UUID in that spelling.
pub fn is_guid(id: &str) -> bool {
    let bits = id.bytes().try_fold(0u128, |n, b| n.checked_mul(32)?.checked_add(DIGITS.iter().position(|d| *d == b)? as u128));
    id.len() == 26 && bits.is_some_and(|b| b >> 76 & 0xf == 4 && b >> 62 & 3 == 2)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_ids_are_guids_and_differ() {
        let ids: std::collections::BTreeSet<String> = (0..1000).map(|_| new_id().expect("id")).collect();
        assert_eq!(ids.len(), 1000);
        assert!(ids.iter().all(|id| is_guid(id)));
        for not in ["", "softwood", "6-mm-end-mill", "00000000000000000000000000", "zzzzzzzzzzzzzzzzzzzzzzzzzz"] {
            assert!(!is_guid(not), "{not}");
        }
    }
}

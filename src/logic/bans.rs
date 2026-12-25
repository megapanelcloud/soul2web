//! Bans of addresses as the server lists them.

use std::net::IpAddr;

use serde_json::Value;

/// Whether a ban of `address` still holds at `now` (Unix seconds). `entries` is the server's
/// list, one object of `banned-ips.json` each; an address that it says is banned but that is
/// not in the list counts as banned.
pub fn holds(entries: &[String], address: IpAddr, now: u64) -> bool {
    let mut found = false;
    for entry in entries {
        let Ok(entry) = serde_json::from_str::<Value>(entry) else {
            continue;
        };
        let ip = entry.get("ip").and_then(Value::as_str);
        let ip = ip.and_then(|ip| ip.parse::<IpAddr>().ok());
        if ip.map(|ip| ip.to_canonical()) != Some(address) {
            continue;
        }
        found = true;
        let expires = entry.get("expires").and_then(Value::as_str);
        let end = expires.and_then(unix_time);
        if end.is_none_or(|end| end >= now) {
            return true;
        }
    }
    !found
}

/// The moment of `yyyy-MM-dd HH:mm:ss +hhmm`, as the ban lists write it; `None` for anything
/// else, such as `forever`.
fn unix_time(text: &str) -> Option<u64> {
    let mut parts = text.split_whitespace();
    let (date, time, zone) = (parts.next()?, parts.next()?, parts.next()?);
    let numbers = |text: &str, by: char| -> Option<[i64; 3]> {
        let mut all = text.splitn(3, by).map(|n| n.parse::<i64>().ok());
        Some([all.next()??, all.next()??, all.next()??])
    };
    let [year, month, day] = numbers(date, '-')?;
    let [hour, minute, second] = numbers(time, ':')?;
    let offset: i64 = zone.parse().ok()?;
    let plausible = (1970..=9999).contains(&year)
        && (1..=12).contains(&month)
        && (1..=31).contains(&day)
        && (-1800..=1800).contains(&offset);
    if !plausible {
        return None;
    }
    // Days since 1970 of a date of the Gregorian calendar, with years that begin in March.
    let year = year - i64::from(month <= 2);
    let month = (month + 9) % 12;
    let days = year * 365 + year / 4 - year / 100 + year / 400 + (153 * month + 2) / 5 + day;
    let days = days - 719_469;
    let offset = offset / 100 * 3600 + offset % 100 * 60;
    let moment = days * 86_400 + hour * 3600 + minute * 60 + second - offset;
    u64::try_from(moment).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_of_the_ban_lists() {
        assert_eq!(unix_time("1970-01-02 00:00:00 +0000"), Some(86_400));
        assert_eq!(unix_time("1970-01-02 01:00:00 +0100"), Some(86_400));
        assert_eq!(unix_time("2000-02-29 12:00:00 +0000"), Some(951_825_600));
        assert_eq!(unix_time("2026-12-25 16:00:00 +0100"), Some(1_798_210_800));
        assert_eq!(unix_time("2026-03-01 00:00:00 -0330"), Some(1_772_335_800));
        assert_eq!(unix_time("forever"), None);
        assert_eq!(unix_time("2026-13-01 00:00:00 +0000"), None);
    }

    #[test]
    fn a_ban_that_ran_out_holds_nobody() {
        let ban = |ip: &str, expires: &str| format!(r#"{{"ip":"{ip}","expires":"{expires}"}}"#);
        let at: IpAddr = [203, 0, 113, 5].into();
        let old = ban("203.0.113.5", "1970-01-02 00:00:00 +0000");
        let forever = ban("203.0.113.5", "forever");
        let other = ban("203.0.113.6", "forever");
        assert!(holds(std::slice::from_ref(&forever), at, 100_000));
        assert!(holds(std::slice::from_ref(&old), at, 80_000));
        assert!(!holds(&[old.clone(), other], at, 100_000));
        assert!(holds(&[old, forever], at, 100_000));
        // The server says it is banned, and the list does not say otherwise.
        assert!(holds(&[], at, 100_000));
    }
}

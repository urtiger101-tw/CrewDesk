//! Relative and local activity labels.
pub(super) const MINUTE_MS: i64 = 60_000;
pub(super) const HOUR_MS: i64 = 60 * MINUTE_MS;
pub(super) const DAY_MS: i64 = 24 * HOUR_MS;

/// Short relative label for an activity instant. Minutes and hours use elapsed time.
/// Day-level labels and the older calendar date use UTC day boundaries, because this
/// pure function has no local timezone. Future instants read as "just now".
pub fn relative_activity(at_ms: i64, now_ms: i64, zh: bool) -> String {
    let elapsed = now_ms.saturating_sub(at_ms);
    activity_label(elapsed, at_ms, now_ms, zh)
}

/// Elapsed time is UTC; calendar values may use the local timezone for dates.
pub(super) fn activity_label(elapsed: i64, at_ms: i64, now_ms: i64, zh: bool) -> String {
    if elapsed < MINUTE_MS {
        return String::from(if zh { "剛剛" } else { "just now" });
    }
    if elapsed < HOUR_MS {
        let minutes = elapsed / MINUTE_MS;
        return if zh {
            format!("{minutes} 分鐘前")
        } else {
            format!("{minutes} min ago")
        };
    }
    if elapsed < DAY_MS {
        let hours = elapsed / HOUR_MS;
        return if zh {
            format!("{hours} 小時前")
        } else {
            format!("{hours} h ago")
        };
    }
    let days = now_ms.div_euclid(DAY_MS) - at_ms.div_euclid(DAY_MS);
    match days {
        1 => String::from(if zh { "昨天" } else { "yesterday" }),
        2..=6 => {
            if zh {
                format!("{days} 天前")
            } else {
                format!("{days} days ago")
            }
        }
        _ => {
            let (year, month, day) = civil_from_days(at_ms.div_euclid(DAY_MS));
            format!("{year:04}-{month:02}-{day:02}")
        }
    }
}

/// Convert an epoch instant for local calendar display; keep elapsed durations UTC.
pub(super) fn local_calendar_ms(at_ms: i64) -> Option<i64> {
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
        use windows_sys::Win32::System::Time::{
            FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
        };
        let ticks =
            u64::try_from(at_ms.checked_add(11_644_473_600_000)?.checked_mul(10_000)?).ok()?;
        let utc = FILETIME {
            dwLowDateTime: ticks as u32,
            dwHighDateTime: (ticks >> 32) as u32,
        };
        let mut local = FILETIME::default();
        let mut utc_system = SYSTEMTIME::default();
        let mut local_system = SYSTEMTIME::default();
        // Both pointers reference live, initialized values for the duration of the call.
        if unsafe { FileTimeToSystemTime(&utc, &mut utc_system) } == 0
            || unsafe {
                SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_system, &mut local_system)
            } == 0
            || unsafe { SystemTimeToFileTime(&local_system, &mut local) } == 0
        {
            return None;
        }
        let ticks = (u64::from(local.dwHighDateTime) << 32) | u64::from(local.dwLowDateTime);
        i64::try_from(ticks / 10_000)
            .ok()?
            .checked_sub(11_644_473_600_000)
    }
    #[cfg(unix)]
    {
        let seconds = libc::time_t::try_from(at_ms.div_euclid(1000)).ok()?;
        let mut local = std::mem::MaybeUninit::<libc::tm>::uninit();
        // localtime_r initializes the output on success and retains no pointers.
        if unsafe { libc::localtime_r(&seconds, local.as_mut_ptr()) }.is_null() {
            return None;
        }
        let local = unsafe { local.assume_init() };
        at_ms.checked_add(local.tm_gmtoff.checked_mul(1000)?)
    }
}

pub fn relative_activity_local(at_ms: i64, now_ms: i64, zh: bool) -> String {
    let elapsed = now_ms.saturating_sub(at_ms);
    if elapsed < DAY_MS {
        return relative_activity(at_ms, now_ms, zh);
    }
    match (local_calendar_ms(at_ms), local_calendar_ms(now_ms)) {
        (Some(at), Some(now)) => activity_label(elapsed, at, now, zh),
        _ => relative_activity(at_ms, now_ms, zh),
    }
}

pub fn local_activity_timestamp(at_ms: i64) -> Option<String> {
    let local = local_calendar_ms(at_ms)?;
    let (year, month, day) = civil_from_days(local.div_euclid(DAY_MS));
    let seconds = local.rem_euclid(DAY_MS) / 1000;
    Some(format!(
        "{year:04}-{month:02}-{day:02} {:02}:{:02}:{:02}",
        seconds / 3600,
        seconds / 60 % 60,
        seconds % 60
    ))
}

/// Inverse of days-from-civil (H. Hinnant's algorithm): days since 1970-01-01 to (year, month, day).
pub(super) fn civil_from_days(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    (year, month, day)
}

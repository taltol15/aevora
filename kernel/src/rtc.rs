//! The battery-backed real-time clock (CMOS RTC, ports 0x70/0x71).
use x86_64::instructions::port::Port;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct DateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl core::fmt::Display for DateTime {
    fn fmt(&self, f: &mut core::fmt::Formatter) -> core::fmt::Result {
        write!(f, "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC", self.year, self.month, self.day, self.hour, self.minute, self.second)
    }
}

fn cmos(reg: u8) -> u8 {
    x86_64::instructions::interrupts::without_interrupts(|| unsafe {
        Port::<u8>::new(0x70).write(reg | 0x80); // keep NMIs disabled
        Port::<u8>::new(0x71).read()
    })
}

fn updating() -> bool {
    cmos(0x0A) & 0x80 != 0
}

fn raw() -> [u8; 7] {
    while updating() {
        core::hint::spin_loop();
    }
    [cmos(0x00), cmos(0x02), cmos(0x04), cmos(0x07), cmos(0x08), cmos(0x09), cmos(0x32)]
}

/// The current date and time, as the firmware keeps it (normally UTC).
pub fn now() -> DateTime {
    // Read until two reads agree, so we never mix values across an update.
    let mut r = raw();
    loop {
        let again = raw();
        if again == r {
            break;
        }
        r = again;
    }
    let status_b = cmos(0x0B);
    let bcd = |v: u8| if status_b & 0x04 == 0 { (v & 0x0F) + (v >> 4) * 10 } else { v };
    let [sec, min, hour_raw, day, month, year, century] = r;
    let mut hour = bcd(hour_raw & 0x7F);
    if status_b & 0x02 == 0 {
        // 12-hour clock: bit 7 means PM; 12 AM is midnight.
        hour = (hour % 12) + if hour_raw & 0x80 != 0 { 12 } else { 0 };
    }
    let century = match bcd(century) {
        c @ 19..=21 => c as u16,
        _ => 20,
    };
    DateTime { year: century * 100 + bcd(year) as u16, month: bcd(month), day: bcd(day), hour, minute: bcd(min), second: bcd(sec) }
}

impl DateTime {
    /// Seconds since 1970-01-01 00:00 UTC.
    pub fn unix(&self) -> u64 {
        // Days from civil (Howard Hinnant's algorithm).
        let (y, m) = if self.month <= 2 { (self.year as i64 - 1, self.month as i64 + 9) } else { (self.year as i64, self.month as i64 - 3) };
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let doy = (153 * m + 2) / 5 + self.day as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        let days = era * 146_097 + doe - 719_468;
        (days * 86_400 + self.hour as i64 * 3600 + self.minute as i64 * 60 + self.second as i64).max(0) as u64
    }

    pub fn from_unix(secs: u64) -> DateTime {
        let days = (secs / 86_400) as i64 + 719_468;
        let rem = secs % 86_400;
        let era = days.div_euclid(146_097);
        let doe = days - era * 146_097;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        let year = (yoe + era * 400 + if month <= 2 { 1 } else { 0 }) as u16;
        DateTime { year, month, day, hour: (rem / 3600) as u8, minute: (rem / 60 % 60) as u8, second: (rem % 60) as u8 }
    }
}

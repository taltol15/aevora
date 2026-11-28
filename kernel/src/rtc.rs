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

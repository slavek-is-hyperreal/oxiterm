//! End-to-end tests, boundary checks, and property tests for `std/date`.
#![allow(clippy::pedantic)]

#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;
mod common;

use common::{run_log, Prog};
use oxiscript_runtime::{Limits, Value};

/// Independent Rust reference implementation of proleptic Gregorian calendar math
/// (Howard Hinnant algorithm) for differential verification against OxiScript `std/date`.
fn ref_is_leap(y: i32) -> bool {
    let y = y as i64;
    y % 4 == 0 && (y % 100 != 0 || y % 400 == 0)
}

fn ref_days_in_month(y: i32, m: i32) -> i32 {
    match m {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if ref_is_leap(y) {
                29
            } else {
                28
            }
        }
        _ => unreachable!(),
    }
}

fn ref_days_from_civil(y: i32, m: i32, d: i32) -> i64 {
    let m = m as i64;
    let y = y as i64 - if m <= 2 { 1 } else { 0 };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn ref_civil_from_days(z: i64) -> (i32, i32, i32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = mp + if mp < 10 { 3 } else { -9 };
    let y = y + if m <= 2 { 1 } else { 0 };
    (y as i32, m as i32, d as i32)
}

fn ref_iso_weekday(days: i64) -> i32 {
    // 1970-01-01 (days = 0) was Thursday (4).
    ((days + 3).rem_euclid(7) + 1) as i32
}

fn ref_day_of_year(y: i32, m: i32, d: i32) -> i32 {
    (ref_days_from_civil(y, m, d) - ref_days_from_civil(y, 1, 1) + 1) as i32
}

#[test]
fn date_validation_calendar_queries_and_formatting() {
    let src = r#"
import { Log } from "host:log";
import {
  Date, DateTime, date, dateTime, isLeapYear, daysInMonth, daysInYear,
  parseDate, parseDateTime, fromEpochMs, civilFromDays, daysFromCivil
} from "std/date";
import { isErr, isOk } from "std/result";
import { I32_MIN, I32_MAX } from "std/math";

export function main(log: Log): void {
  // Invalid dates rejected as Result errors
  log.write(2, `bad_dates=${isErr(date(2023, 2, 29))},${isErr(date(1900, 2, 29))},${isErr(date(2024, 2, 30))},${isErr(date(2024, 4, 31))},${isErr(date(2024, 0, 1))},${isErr(date(2024, 13, 1))},${isErr(date(2024, 1, 0))},${isErr(date(-100, 2, 29))},${isErr(date(I32_MIN, 1, 1))},${isErr(date(I32_MAX, 1, 1))}`);

  // Invalid times rejected
  log.write(2, `bad_times=${isErr(dateTime(2024, 1, 1, 24, 0, 0, 0))},${isErr(dateTime(2024, 1, 1, -1, 0, 0, 0))},${isErr(dateTime(2024, 1, 1, 0, 60, 0, 0))},${isErr(dateTime(2024, 1, 1, 0, 0, 60, 0))},${isErr(dateTime(2024, 1, 1, 0, 0, 0, 1000))}`);

  // Leap year boundaries: 0, -4, -100, -400, 1900, 2000, 2024, 2100
  log.write(2, `leap=${isLeapYear(0)},${isLeapYear(-4)},${isLeapYear(-100)},${isLeapYear(-400)},${isLeapYear(1900)},${isLeapYear(2000)},${isLeapYear(2024)},${isLeapYear(2100)}`);
  log.write(2, `diy=${daysInYear(0)},${daysInYear(1900)},${daysInYear(2000)},${daysInYear(2024)}`);
  log.write(2, `dim_ok=${isOk(daysInMonth(2024, 2))},${isErr(daysInMonth(2024, 0))},${isErr(daysInMonth(2024, 13))}`);

  // Known calendar dates: 0, negative, 1900, 1970, 2000, 2024, 9999
  const d0 = parseDate("0000-02-29");
  const dNeg = parseDate("-000001-12-31");
  const dNegLeap = parseDate("-000400-02-29");
  const dEpoch = parseDate("1970-01-01");
  const d9999 = parseDate("9999-12-31");
  const dExp = parseDate("+010000-01-01");
  switch (d0.kind) {
    case "ok":
      log.write(2, `d0=${d0.value.toISOString()}|days=${d0.value.toDays()}|dow=${d0.value.dayOfWeek()}|doy=${d0.value.dayOfYear()}`);
    case "err":
      log.write(2, "err");
  }
  switch (dNeg.kind) {
    case "ok":
      log.write(2, `dNeg=${dNeg.value.toISOString()}|days=${dNeg.value.toDays()}|dow=${dNeg.value.dayOfWeek()}|doy=${dNeg.value.dayOfYear()}`);
    case "err":
      log.write(2, "err");
  }
  switch (dNegLeap.kind) {
    case "ok":
      log.write(2, `dNegLeap=${dNegLeap.value.toISOString()}|dim=${dNegLeap.value.daysInMonth()}|doy=${dNegLeap.value.dayOfYear()}`);
    case "err":
      log.write(2, "err");
  }
  switch (dEpoch.kind) {
    case "ok":
      log.write(2, `epoch=${dEpoch.value.toISOString()}|days=${dEpoch.value.toDays()}|dow=${dEpoch.value.dayOfWeek()}|doy=${dEpoch.value.dayOfYear()}`);
    case "err":
      log.write(2, "err");
  }
  switch (d9999.kind) {
    case "ok":
      log.write(2, `d9999=${d9999.value.toISOString()}|days=${d9999.value.toDays()}|dow=${d9999.value.dayOfWeek()}|doy=${d9999.value.dayOfYear()}`);
    case "err":
      log.write(2, "err");
  }
  switch (dExp.kind) {
    case "ok":
      log.write(2, `dExp=${dExp.value.toISOString()}|days=${dExp.value.toDays()}`);
    case "err":
      log.write(2, "err");
  }

  // Value semantics check: copies do not alias
  const orig = fromEpochMs(0);
  const copy = orig;
  log.write(2, `val=${orig.equals(copy)},${orig.toISOString()}`);

  // Direct daysFromCivil / civilFromDays check
  log.write(2, `dfc_err=${isErr(daysFromCivil(2023, 2, 29))},${isErr(civilFromDays(999999999999))}`);
}
"#;
    run_log(
        src,
        &[
            "bad_dates=true,true,true,true,true,true,true,true,true,true",
            "bad_times=true,true,true,true,true",
            "leap=true,true,false,true,false,true,true,false",
            "diy=366,365,366,366",
            "dim_ok=true,true,true",
            "d0=0000-02-29|days=-719469|dow=2|doy=60",
            "dNeg=-000001-12-31|days=-719529|dow=5|doy=365",
            "dNegLeap=-000400-02-29|dim=29|doy=60",
            "epoch=1970-01-01|days=0|dow=4|doy=1",
            "d9999=9999-12-31|days=2932896|dow=5|doy=365",
            "dExp=+010000-01-01|days=2932897",
            "val=true,1970-01-01T00:00:00.000Z",
            "dfc_err=true,true",
        ],
    );
}

#[test]
fn iso8601_parsing_timezone_offsets_and_errors() {
    let src = r#"
import { Log } from "host:log";
import { parseDate, parseDateTime } from "std/date";
import { isErr } from "std/result";

function showDT(s: string): string {
  const r = parseDateTime(s);
  switch (r.kind) {
    case "ok":
      return r.value.toISOString();
    case "err":
      return "ERR";
  }
}

export function main(log: Log): void {
  // Standard Z and fractional seconds (1, 2, 3, >3 digits)
  log.write(2, showDT("1970-01-01T00:00:00Z"));
  log.write(2, showDT("2024-02-29t23:59:59.5z"));
  log.write(2, showDT("2024-02-29T12:34:56.05Z"));
  log.write(2, showDT("2024-02-29T12:34:56.789123Z"));

  // Positive and negative offsets converted to UTC across day/month/year/leap boundaries
  log.write(2, showDT("2024-06-01T12:00:00+02:00"));
  log.write(2, showDT("2024-03-01T01:00:00+02:00"));
  log.write(2, showDT("2024-02-29T23:30:00-02:00"));
  log.write(2, showDT("2024-01-01T00:15:30.250+05:30"));
  log.write(2, showDT("0000-01-01T00:00:00+01:00"));
  log.write(2, showDT("-000001-12-31T23:30:00-01:00"));
  log.write(2, showDT("2024-05-10T10:00:00+0530"));
  log.write(2, showDT("2024-05-10T10:00:00-00:00"));

  // Invalid date & datetime strings
  log.write(2, `bad_d=${isErr(parseDate(""))},${isErr(parseDate("2024-2-01"))},${isErr(parseDate("2024-01-01x"))},${isErr(parseDate("-000000-01-01"))},${isErr(parseDate("2024/01/01"))}`);
  log.write(2, `bad_dt=${isErr(parseDateTime("2024-01-01"))},${isErr(parseDateTime("2024-01-01T12:00:00"))},${isErr(parseDateTime("2024-01-01T12:00:00.Z"))},${isErr(parseDateTime("2024-01-01T24:00:00Z"))},${isErr(parseDateTime("2024-01-01T12:00:00+24:00"))},${isErr(parseDateTime("2024-01-01T12:00:00+00:60"))},${isErr(parseDateTime("2024-01-01T12:00:00Z "))}`);
}
"#;
    run_log(
        src,
        &[
            "1970-01-01T00:00:00.000Z",
            "2024-02-29T23:59:59.500Z",
            "2024-02-29T12:34:56.050Z",
            "2024-02-29T12:34:56.789Z",
            "2024-06-01T10:00:00.000Z",
            "2024-02-29T23:00:00.000Z",
            "2024-03-01T01:30:00.000Z",
            "2023-12-31T18:45:30.250Z",
            "-000001-12-31T23:00:00.000Z",
            "0000-01-01T00:30:00.000Z",
            "2024-05-10T04:30:00.000Z",
            "2024-05-10T10:00:00.000Z",
            "bad_d=true,true,true,true,true",
            "bad_dt=true,true,true,true,true,true,true",
        ],
    );
}

#[test]
fn date_arithmetic_end_of_month_clamping_and_comparisons() {
    let src = r#"
import { Log } from "host:log";
import {
  Date, DateTime, date, parseDate, parseDateTime, fromEpochMs,
  addDays, addMonths, addYears, diffDays, diffMs, compareDates, compareDateTimes
} from "std/date";
import { isErr } from "std/result";
import { I64_MIN, I64_MAX } from "std/math";

function showAddM(s: string, m: i64): string {
  const d = parseDate(s);
  switch (d.kind) {
    case "ok": {
      const r = d.value.addMonths(m);
      switch (r.kind) {
        case "ok": return r.value.toISOString();
        case "err": return "ERR";
      }
    }
    case "err": return "ERR";
  }
}

function showAddY(s: string, y: i64): string {
  const d = parseDate(s);
  switch (d.kind) {
    case "ok": {
      const r = d.value.addYears(y);
      switch (r.kind) {
        case "ok": return r.value.toISOString();
        case "err": return "ERR";
      }
    }
    case "err": return "ERR";
  }
}

export function main(log: Log): void {
  // End-of-month clamping rules
  log.write(2, `eom=${showAddM("2024-01-31", 1)},${showAddM("2023-01-31", 1)},${showAddM("2024-03-31", -1)},${showAddM("2023-03-31", -1)},${showAddM("2024-01-31", 2)},${showAddM("2024-01-31", -1)},${showAddM("0000-01-31", -1)},${showAddM("2024-05-31", 1)}`);
  log.write(2, `eoy=${showAddY("2024-02-29", 1)},${showAddY("2024-02-29", 4)},${showAddY("2024-02-29", -24)},${showAddY("2024-02-29", -124)},${showAddY("2024-02-29", -2024)}`);

  // Days across year 0 and epoch
  const negLast = parseDate("-000001-12-31");
  const yr0First = parseDate("0000-01-01");
  switch (negLast.kind) {
    case "ok":
      switch (yr0First.kind) {
        case "ok": {
          const next = addDays(negLast.value, 1);
          switch (next.kind) {
            case "ok":
              log.write(2, `yr0=${next.value.equals(yr0First.value)},${diffDays(yr0First.value, negLast.value)},${compareDates(negLast.value, yr0First.value)},${negLast.value.isBefore(yr0First.value)},${yr0First.value.isAfter(negLast.value)}`);
            case "err":
              log.write(2, "err");
          }
        }
        case "err": log.write(2, "err");
      }
    case "err": log.write(2, "err");
  }

  // DateTime arithmetic & diffs & overflow safety
  const dt1 = parseDateTime("2024-01-31T14:30:45.123Z");
  const dt2 = parseDateTime("2024-02-29T14:30:45.123Z");
  switch (dt1.kind) {
    case "ok":
      switch (dt2.kind) {
        case "ok": {
          const m1 = dt1.value.addMonths(1);
          const h1 = dt1.value.addHours(24);
          const dDiff = diffMs(dt2.value, dt1.value);
          switch (m1.kind) {
            case "ok":
              switch (h1.kind) {
                case "ok":
                  switch (dDiff.kind) {
                    case "ok":
                      log.write(2, `dt=${m1.value.equals(dt2.value)},${h1.value.toISOString()},${dDiff.value},${compareDateTimes(dt1.value, dt2.value)},${dt1.value.isBefore(dt2.value)},${dt2.value.isAfter(dt1.value)}`);
                    case "err": log.write(2, "err");
                  }
                case "err": log.write(2, "err");
              }
            case "err": log.write(2, "err");
          }
        }
        case "err": log.write(2, "err");
      }
    case "err": log.write(2, "err");
  }

  // Overflow returns Err instead of trapping
  const dtMax = parseDateTime("1970-01-01T00:00:00Z");
  switch (dtMax.kind) {
    case "ok": {
      const overMs = dtMax.value.addMilliseconds(I64_MAX);
      switch (overMs.kind) {
        case "ok": {
          const over2 = overMs.value.addMilliseconds(1);
          log.write(2, `ovf=${isErr(over2)},${isErr(diffMs(overMs.value, fromEpochMs(I64_MIN)))}`);
        }
        case "err": log.write(2, "err");
      }
    }
    case "err": log.write(2, "err");
  }
  const dMax = date(999999999, 12, 31);
  switch (dMax.kind) {
    case "ok":
      log.write(2, `d_ovf=${isErr(addDays(dMax.value, 1))},${isErr(addMonths(dMax.value, 1))},${isErr(addYears(dMax.value, 1))}`);
    case "err": log.write(2, "err");
  }
}
"#;
    run_log(
        src,
        &[
            "eom=2024-02-29,2023-02-28,2024-02-29,2023-02-28,2024-03-31,2023-12-31,-000001-12-31,2024-06-30",
            "eoy=2025-02-28,2028-02-29,2000-02-29,1900-02-28,0000-02-29",
            "yr0=true,1,-1,true,true",
            "dt=true,2024-02-01T14:30:45.123Z,2505600000,-1,true,true",
            "ovf=true,true",
            "d_ovf=true,true,true",
        ],
    );
}

#[test]
fn duration_parsing_formatting_and_addition() {
    let src = r#"
import { Log } from "host:log";
import {
  Duration, zeroDuration, duration, parseDuration, formatDuration,
  parseDateTime, addDuration
} from "std/date";
import { isErr } from "std/result";

function showAdd(dtStr: string, durStr: string): string {
  const dt = parseDateTime(dtStr);
  const dur = parseDuration(durStr);
  switch (dt.kind) {
    case "ok":
      switch (dur.kind) {
        case "ok": {
          const res = addDuration(dt.value, dur.value);
          switch (res.kind) {
            case "ok": return `${res.value.toISOString()}|${dur.value.toISOString()}`;
            case "err": return "ERR_ADD";
          }
        }
        case "err": return "ERR_DUR";
      }
    case "err": return "ERR_DT";
  }
}

export function main(log: Log): void {
  log.write(2, showAdd("2024-01-31T10:20:30.400Z", "P1M"));
  log.write(2, showAdd("2024-02-29T12:00:00Z", "P1Y1M"));
  log.write(2, showAdd("2024-01-01T00:00:00Z", "P1Y2M3W4DT5H6M7.890S"));
  log.write(2, showAdd("2024-01-01T00:00:00Z", "PT1.5H"));
  log.write(2, showAdd("2024-01-01T00:00:00Z", "PT0,5M"));
  log.write(2, showAdd("2024-01-01T01:00:00Z", "-P1DT2H30M0.250S"));
  log.write(2, showAdd("2024-01-01T00:00:00Z", "PT0S"));
  log.write(2, showAdd("1970-01-01T00:00:00Z", "PT9007199254740993S"));

  // Zero duration and constructors
  const z = zeroDuration();
  const c = duration(0, 0, 0, 2, 3, 4, 5, 50);
  log.write(2, `z=${z.isZero()},${z.toISOString()}|c=${c.toISOString()}`);

  // Invalid durations (anchored, strict ordering, valid fractions, no overflow traps)
  log.write(2, `bad=${isErr(parseDuration(""))},${isErr(parseDuration("P"))},${isErr(parseDuration("-P"))},${isErr(parseDuration("PT"))},${isErr(parseDuration("P1DT"))},${isErr(parseDuration("xxP1Dyy"))},${isErr(parseDuration("P1Dfoo"))},${isErr(parseDuration("P1D2Y"))},${isErr(parseDuration("P1Y2Y"))},${isErr(parseDuration("PT1S2H"))},${isErr(parseDuration("PT1.5M2S"))},${isErr(parseDuration("P1.5D"))},${isErr(parseDuration("PT1.S"))},${isErr(parseDuration("P99999999999999999999Y"))}`);
}
"#;
    run_log(
        src,
        &[
            "2024-02-29T10:20:30.400Z|P1M",
            "2025-03-29T12:00:00.000Z|P1Y1M",
            "2025-03-26T05:06:07.890Z|P1Y2M3W4DT5H6M7.89S",
            "2024-01-01T01:30:00.000Z|PT1H30M",
            "2024-01-01T00:00:30.000Z|PT30S",
            "2023-12-30T22:29:59.750Z|-P1DT2H30M0.25S",
            "2024-01-01T00:00:00.000Z|PT0S",
            "+285428751-11-12T07:36:33.000Z|PT9007199254740993S",
            "z=true,PT0S|c=P2DT3H4M5.05S",
            "bad=true,true,true,true,true,true,true,true,true,true,true,true,true,true",
        ],
    );
}

#[test]
fn date_datetime_duration_work_in_collections() {
    let src = r#"
import { Log } from "host:log";
import { Map, Set } from "std/collections";
import { Date, DateTime, Duration, date, fromEpochMs, parseDuration } from "std/date";

export function main(log: Log): void {
  const m = new Map<Date, string>();
  const s = new Set<DateTime>();
  const ds = new Set<Duration>();
  const d1 = date(2024, 2, 29);
  const d2 = date(2024, 2, 29);
  const d3 = date(1970, 1, 1);
  switch (d1.kind) {
    case "ok":
      switch (d2.kind) {
        case "ok":
          switch (d3.kind) {
            case "ok": {
              m.set(d1.value, "leap");
              m.set(d3.value, "epoch");
              m.set(d2.value, "leap2");
              log.write(2, `map=${m.size()},${m.get(d1.value) ?? ""}`);
            }
            case "err": {}
          }
        case "err": {}
      }
    case "err": {}
  }
  s.add(fromEpochMs(1000));
  s.add(fromEpochMs(1000));
  s.add(fromEpochMs(-1000));
  const dur = parseDuration("PT1H");
  switch (dur.kind) {
    case "ok": {
      ds.add(dur.value);
      ds.add(dur.value);
      log.write(2, `sets=${s.size()},${ds.size()}`);
    }
    case "err": {}
  }
}
"#;
    run_log(src, &["map=2,leap2", "sets=2,1"]);
}

#[test]
fn property_roundtrip_and_differential_against_rust_reference() {
    let src = r#"
import { Log } from "host:log";
import {
  date, civilFromDays, daysFromCivil, fromEpochMs, parseDate, parseDateTime,
  isLeapYear, daysInMonth
} from "std/date";

@host export function check_day_roundtrip(days: i64): i32 {
  const r = civilFromDays(days);
  switch (r.kind) {
    case "ok": {
      const d = r.value;
      const back = daysFromCivil(d.year(), d.month(), d.day());
      switch (back.kind) {
        case "ok": {
          if (back.value !== days) { return 1; }
          if (d.toDays() !== days) { return 2; }
          // ISO string round-trip for years in 4-digit and 6-digit expanded forms
          if (d.year() >= -999999 && d.year() <= 999999) {
            const p = parseDate(d.toISOString());
            switch (p.kind) {
              case "ok":
                if (!p.value.equals(d)) { return 3; }
              case "err":
                return 4;
            }
          }
          return 0;
        }
        case "err":
          return 5;
      }
    }
    case "err":
      return 6;
  }
}

@host export function get_civil_packed(days: i64): i64 {
  // Pack y, m, d, dow, doy into log/return? Instead return individual fields via exports below.
  const r = civilFromDays(days);
  switch (r.kind) {
    case "ok":
      return ((r.value.year() as i64) << 20i64) ^ ((r.value.month() as i64) << 12i64) ^ ((r.value.day() as i64) << 6i64) ^ (r.value.dayOfWeek() as i64);
    case "err":
      return -1;
  }
}

@host export function get_doy(days: i64): i32 {
  const r = civilFromDays(days);
  switch (r.kind) {
    case "ok": return r.value.dayOfYear();
    case "err": return -1;
  }
}

@host export function check_epoch_ms_roundtrip(ms: i64): i32 {
  const dt = fromEpochMs(ms);
  if (dt.toEpochMs() !== ms) {
    return 1;
  }
  const iso = dt.toISOString();
  const parsed = parseDateTime(iso);
  switch (parsed.kind) {
    case "ok":
      if (!parsed.value.equals(dt)) { return 2; }
      return 0;
    case "err":
      return 3;
  }
}

@host export function check_leap_and_dim(y: i32, m: i32): i32 {
  const leap = isLeapYear(y) ? 1 : 0;
  const r = daysInMonth(y, m);
  switch (r.kind) {
    case "ok":
      return leap * 100 + r.value;
    case "err":
      return -1;
  }
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;
    let wasm = common::compile(src);
    let limits = Limits {
        fuel_per_call: 50_000_000,
        ..Limits::default()
    };
    let mut p = Prog::from_wasm_limits(wasm, limits);

    // 1. Dense ranges around key calendar boundaries:
    //    - year 0 & negative transition (-720_000 .. -719_000)
    //    - 1900 non-leap (-26_000 .. -25_000)
    //    - 1970 epoch (-500 .. 500)
    //    - 2000 & 2024 leap (10_950 .. 11_350, 19_700 .. 20_100)
    //    - 9999 / 10000 boundary (2_932_500 .. 2_933_200)
    let mut day_samples: Vec<i64> = Vec::new();
    for range in [
        -720_000i64..=-719_200,
        -26_000..=-25_200,
        -500..=500,
        10_950..=11_350,
        19_700..=20_100,
        2_932_500..=2_933_100,
    ] {
        day_samples.extend(range);
    }

    // 2. Wide seeded sweep across [-300_000_000, +300_000_000] days (and huge ~+-3e11)
    let mut seed: u64 = fuzz_seed::seed("std_date_days_roundtrip", 0x51a7_da7e_0000_0001);
    let mut next_u64 = || -> u64 {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    for _ in 0..1500 {
        let r = (next_u64() % 600_000_001) as i64 - 300_000_000;
        day_samples.push(r);
    }
    for exp in [1_000_000i64, 10_000_000, 100_000_000, 1_000_000_000, 100_000_000_000, 300_000_000_000] {
        day_samples.push(exp);
        day_samples.push(-exp);
    }

    for &n in &day_samples {
        let rc = p.call("check_day_roundtrip", &[Value::I64(n)]);
        assert_eq!(rc, vec![Value::I32(0)], "day roundtrip failed at n={n}");

        let (ry, rm, rd) = ref_civil_from_days(n);
        let rdow = ref_iso_weekday(n);
        let expected_packed = ((ry as i64) << 20) ^ ((rm as i64) << 12) ^ ((rd as i64) << 6) ^ (rdow as i64);
        let got_packed = p.call("get_civil_packed", &[Value::I64(n)]);
        assert_eq!(got_packed, vec![Value::I64(expected_packed)], "civil mismatch at n={n} (want {ry}-{rm}-{rd} dow={rdow})");

        let rdoy = ref_day_of_year(ry, rm, rd);
        let got_doy = p.call("get_doy", &[Value::I64(n)]);
        assert_eq!(got_doy, vec![Value::I32(rdoy)], "doy mismatch at n={n} ({ry}-{rm}-{rd})");
    }

    // 3. Epoch ms roundtrip + ISO roundtrip (including I64_MIN and I64_MAX)
    let mut ms_samples = vec![
        i64::MIN,
        i64::MIN + 1,
        i64::MIN + 86_400_000,
        -62_167_219_200_000i64, // 0000-01-01T00:00:00Z
        -86_400_001i64,
        -86_400_000i64,
        -1i64,
        0i64,
        1i64,
        86_399_999i64,
        86_400_000i64,
        1_709_251_199_999i64, // 2024-02-29T23:59:59.999Z
        253_402_300_799_999i64, // 9999-12-31T23:59:59.999Z
        i64::MAX - 86_400_000,
        i64::MAX - 1,
        i64::MAX,
    ];
    for _ in 0..500 {
        let span = 63_072_000_000_000i64; // +- 2000 years around epoch
        let m = (next_u64() % (2 * span as u64 + 1)) as i64 - span;
        ms_samples.push(m);
    }
    // Also test exact ISO roundtrip on 6-digit expanded range [-999999..999999]
    for &ms in &ms_samples {
        let r = p.call("check_epoch_ms_roundtrip", &[Value::I64(ms)]);
        // Note: I64_MIN/I64_MAX have 9-digit years (+/-292_278_994), which format with 9 digits
        // (+292278994), while parseIsoDatePrefix expects 4 or 6 digits; verify behavior explicitly.
        let (y, _, _) = ref_civil_from_days(ms.div_euclid(86_400_000));
        if (-999_999..=999_999).contains(&y) {
            assert_eq!(r, vec![Value::I32(0)], "epoch ms roundtrip failed at ms={ms} (year={y})");
        } else {
            // toEpochMs() still roundtrips even for 9-digit years (would only fail at parseDateTime step 3)
            assert!(r == vec![Value::I32(0)] || r == vec![Value::I32(3)], "unexpected rc={r:?} at ms={ms}");
        }
    }

    // 4. Leap year & daysInMonth differential check across century and negative boundaries
    for y in [-400, -100, -4, -1, 0, 1, 4, 100, 400, 1600, 1700, 1800, 1900, 2000, 2023, 2024, 2100, 2400, 9999] {
        let want_leap = if ref_is_leap(y) { 1 } else { 0 };
        for m in 1..=12 {
            let want_dim = ref_days_in_month(y, m);
            let got = p.call("check_leap_and_dim", &[Value::I32(y), Value::I32(m)]);
            assert_eq!(got, vec![Value::I32(want_leap * 100 + want_dim)], "y={y}, m={m}");
        }
    }

    p.finish();
}

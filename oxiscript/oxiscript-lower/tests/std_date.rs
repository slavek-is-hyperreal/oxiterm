//! End-to-end tests, boundary checks, and property tests for `std/date`.
#![allow(clippy::pedantic)]

mod common;
#[path = "../../../testsupport/fuzz_seed.rs"]
mod fuzz_seed;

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
          // ISO string round trip for every year (4-digit and 6..9-digit expanded forms)
          {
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
    for exp in [
        1_000_000i64,
        10_000_000,
        100_000_000,
        1_000_000_000,
        100_000_000_000,
        300_000_000_000,
    ] {
        day_samples.push(exp);
        day_samples.push(-exp);
    }

    for &n in &day_samples {
        let rc = p.call("check_day_roundtrip", &[Value::I64(n)]);
        assert_eq!(rc, vec![Value::I32(0)], "day roundtrip failed at n={n}");

        let (ry, rm, rd) = ref_civil_from_days(n);
        let rdow = ref_iso_weekday(n);
        let expected_packed =
            ((ry as i64) << 20) ^ ((rm as i64) << 12) ^ ((rd as i64) << 6) ^ (rdow as i64);
        let got_packed = p.call("get_civil_packed", &[Value::I64(n)]);
        assert_eq!(
            got_packed,
            vec![Value::I64(expected_packed)],
            "civil mismatch at n={n} (want {ry}-{rm}-{rd} dow={rdow})"
        );

        let rdoy = ref_day_of_year(ry, rm, rd);
        let got_doy = p.call("get_doy", &[Value::I64(n)]);
        assert_eq!(
            got_doy,
            vec![Value::I32(rdoy)],
            "doy mismatch at n={n} ({ry}-{rm}-{rd})"
        );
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
        1_709_251_199_999i64,   // 2024-02-29T23:59:59.999Z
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
    // Exact ISO round trip over the whole i64 range, 9-digit years included (BA-1).
    for &ms in &ms_samples {
        let r = p.call("check_epoch_ms_roundtrip", &[Value::I64(ms)]);
        assert_eq!(
            r,
            vec![Value::I32(0)],
            "epoch ms roundtrip failed at ms={ms}"
        );
    }

    // 4. Leap year & daysInMonth differential check across century and negative boundaries
    for y in [
        -400, -100, -4, -1, 0, 1, 4, 100, 400, 1600, 1700, 1800, 1900, 2000, 2023, 2024, 2100,
        2400, 9999,
    ] {
        let want_leap = if ref_is_leap(y) { 1 } else { 0 };
        for m in 1..=12 {
            let want_dim = ref_days_in_month(y, m);
            let got = p.call("check_leap_and_dim", &[Value::I32(y), Value::I32(m)]);
            assert_eq!(
                got,
                vec![Value::I32(want_leap * 100 + want_dim)],
                "y={y}, m={m}"
            );
        }
    }

    p.finish();
}

// -----------------------------------------------------------------------------
// BAD ACTOR (8.S5 R2): differential fuzz against an independent reference.
//
// The reference below deliberately does not reuse Hinnant's era arithmetic: it counts
// days before a year with signed leap-year counting, adds a month table, inverts by
// adjusting a year estimate, and does all instant arithmetic in i128, so an overflow in
// the guest shows up as a disagreement instead of a matching wrap.
// -----------------------------------------------------------------------------

const BA_DAY: i128 = 86_400_000;
const BA_MAX_YEAR: i128 = 999_999_999;

/// Signed number of leap years in [0, y).
fn ba_leaps_before(y: i128) -> i128 {
    let f = |x: i128| x.div_euclid(4) - x.div_euclid(100) + x.div_euclid(400);
    f(y - 1) - f(-1)
}

fn ba_is_leap(y: i128) -> bool {
    ba_leaps_before(y + 1) - ba_leaps_before(y) == 1
}

/// Days from 0000-01-01 to y-01-01.
fn ba_days_before_year(y: i128) -> i128 {
    365 * y + ba_leaps_before(y)
}

const BA_CUM: [i128; 13] = [0, 0, 31, 59, 90, 120, 151, 181, 212, 243, 273, 304, 334];
const BA_DIM: [i128; 13] = [0, 31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
/// 1970-01-01 counted from 0000-01-01.
const BA_EPOCH: i128 = 719_528;

fn ba_dim(y: i128, m: i128) -> i128 {
    if m == 2 && ba_is_leap(y) {
        29
    } else {
        BA_DIM[m as usize]
    }
}

fn ba_valid(y: i128, m: i128, d: i128) -> bool {
    (-BA_MAX_YEAR..=BA_MAX_YEAR).contains(&y)
        && (1..=12).contains(&m)
        && d >= 1
        && d <= ba_dim(y, m)
}

fn ba_days(y: i128, m: i128, d: i128) -> i128 {
    let leap = if m > 2 && ba_is_leap(y) { 1 } else { 0 };
    ba_days_before_year(y) + BA_CUM[m as usize] + leap + d - 1 - BA_EPOCH
}

fn ba_civil(days: i128) -> (i128, i128, i128) {
    let z = days + BA_EPOCH;
    let mut y = (z * 400).div_euclid(146_097);
    while ba_days_before_year(y) > z {
        y -= 1;
    }
    while ba_days_before_year(y + 1) <= z {
        y += 1;
    }
    let mut rest = z - ba_days_before_year(y);
    let mut m = 1;
    while rest >= ba_dim(y, m) {
        rest -= ba_dim(y, m);
        m += 1;
    }
    (y, m, rest + 1)
}

fn ba_weekday(days: i128) -> i128 {
    // 2024-01-01 was a Monday.
    (days - ba_days(2024, 1, 1)).rem_euclid(7) + 1
}

fn ba_fmt_year(y: i128) -> String {
    if (0..=9999).contains(&y) {
        format!("{y:04}")
    } else if y < 0 {
        format!("-{:06}", -y)
    } else {
        format!("+{y:06}")
    }
}

fn ba_fmt_dt(ms: i64) -> String {
    let ms = ms as i128;
    let days = ms.div_euclid(BA_DAY);
    let tod = ms.rem_euclid(BA_DAY);
    let (y, m, d) = ba_civil(days);
    format!(
        "{}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
        ba_fmt_year(y),
        m,
        d,
        tod / 3_600_000,
        tod / 60_000 % 60,
        tod / 1000 % 60,
        tod % 1000
    )
}

fn ba_fits(v: i128) -> Option<i128> {
    if v >= i64::MIN as i128 && v <= i64::MAX as i128 {
        Some(v)
    } else {
        None
    }
}

/// Reads exactly `n` ASCII digits at `*p`.
fn ba_digits(b: &[u8], p: &mut usize, n: usize) -> Option<i128> {
    if *p + n > b.len() || !b[*p..*p + n].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let v = b[*p..*p + n]
        .iter()
        .fold(0i128, |a, c| a * 10 + (c - b'0') as i128);
    *p += n;
    Some(v)
}

/// Documented grammar: `YYYY-MM-DD` or `[+-]Y{6,9}-MM-DD` (no `-000000`). Returns days.
fn ba_parse_date_prefix(b: &[u8], p: &mut usize) -> Option<i128> {
    let y = if !b.is_empty() && (b[0] == b'+' || b[0] == b'-') {
        let mut e = 1;
        while e < b.len() && b[e].is_ascii_digit() {
            e += 1;
        }
        let n = e - 1;
        if !(6..=9).contains(&n) {
            return None;
        }
        *p = 1;
        let mag = ba_digits(b, p, n)?;
        if b[0] == b'-' {
            if mag == 0 {
                return None;
            }
            -mag
        } else {
            mag
        }
    } else {
        ba_digits(b, p, 4)?
    };
    if b.get(*p) != Some(&b'-') {
        return None;
    }
    *p += 1;
    let m = ba_digits(b, p, 2)?;
    if b.get(*p) != Some(&b'-') {
        return None;
    }
    *p += 1;
    let d = ba_digits(b, p, 2)?;
    if !ba_valid(y, m, d) {
        return None;
    }
    Some(ba_days(y, m, d))
}

fn ba_parse_date(s: &str) -> Option<i128> {
    let b = s.as_bytes();
    let mut p = 0;
    let days = ba_parse_date_prefix(b, &mut p)?;
    if p != b.len() {
        return None;
    }
    Some(days)
}

/// Documented grammar: date `T|t` `HH:MM:SS` [`.` digits+] (`Z|z` | `[+-]HH[:]MM`), UTC in i64.
fn ba_parse_dt(s: &str) -> Option<i64> {
    let b = s.as_bytes();
    let mut p = 0;
    let days = ba_parse_date_prefix(b, &mut p)?;
    if !matches!(b.get(p), Some(b'T' | b't')) {
        return None;
    }
    p += 1;
    let hh = ba_digits(b, &mut p, 2)?;
    if b.get(p) != Some(&b':') {
        return None;
    }
    p += 1;
    let mi = ba_digits(b, &mut p, 2)?;
    if b.get(p) != Some(&b':') {
        return None;
    }
    p += 1;
    let ss = ba_digits(b, &mut p, 2)?;
    let mut ms = 0i128;
    if b.get(p) == Some(&b'.') {
        p += 1;
        let start = p;
        let mut scale = 100;
        while p < b.len() && b[p].is_ascii_digit() {
            ms += (b[p] - b'0') as i128 * scale;
            scale /= 10;
            p += 1;
        }
        if p == start {
            return None;
        }
    }
    let off = match b.get(p) {
        Some(b'Z' | b'z') => {
            p += 1;
            0
        }
        Some(&c @ (b'+' | b'-')) => {
            p += 1;
            let oh = ba_digits(b, &mut p, 2)?;
            if b.get(p) == Some(&b':') {
                p += 1;
            }
            let om = ba_digits(b, &mut p, 2)?;
            if oh > 23 || om > 59 {
                return None;
            }
            let v = (oh * 60 + om) * 60_000;
            if c == b'-' {
                -v
            } else {
                v
            }
        }
        _ => return None,
    };
    if p != b.len() || hh > 23 || mi > 59 || ss > 59 {
        return None;
    }
    let tod = hh * 3_600_000 + mi * 60_000 + ss * 1000 + ms;
    ba_fits(days * BA_DAY + tod - off).map(|v| v as i64)
}

/// Documented ISO 8601 duration grammar; fields in declaration order.
fn ba_parse_dur(s: &str) -> Option<[i64; 8]> {
    let b = s.as_bytes();
    let mut p = 0;
    let neg = match b.first() {
        Some(b'-') => {
            p = 1;
            true
        }
        Some(b'+') => {
            p = 1;
            false
        }
        _ => false,
    };
    if b.get(p) != Some(&b'P') {
        return None;
    }
    p += 1;
    let mut f = [0i128; 8];
    let mut any = false;
    let read_int = |p: &mut usize| -> Result<Option<i128>, ()> {
        let start = *p;
        let mut v: i128 = 0;
        while *p < b.len() && b[*p].is_ascii_digit() {
            v = v * 10 + (b[*p] - b'0') as i128;
            if v > i64::MAX as i128 {
                return Err(());
            }
            *p += 1;
        }
        Ok(if *p == start { None } else { Some(v) })
    };
    let mut last = 0;
    while p < b.len() && b[p] != b'T' {
        let v = read_int(&mut p).ok()??;
        let slot = match b.get(p)? {
            b'Y' => 1,
            b'M' => 2,
            b'W' => 3,
            b'D' => 4,
            _ => return None,
        };
        if slot <= last {
            return None;
        }
        last = slot;
        f[slot - 1] = v;
        any = true;
        p += 1;
    }
    if b.get(p) == Some(&b'T') {
        p += 1;
        let mut last = 0;
        let mut frac_seen = false;
        let mut present = false;
        while p < b.len() {
            if frac_seen {
                return None;
            }
            let v = read_int(&mut p).ok()??;
            let mut frac: Option<(i128, i128)> = None;
            if matches!(b.get(p), Some(b'.' | b',')) {
                p += 1;
                let (mut fv, mut fd, mut n) = (0i128, 1i128, 0);
                while p < b.len() && b[p].is_ascii_digit() {
                    if n < 9 {
                        fv = fv * 10 + (b[p] - b'0') as i128;
                        fd *= 10;
                    }
                    n += 1;
                    p += 1;
                }
                if n == 0 {
                    return None;
                }
                frac = Some((fv, fd));
            }
            let slot = match b.get(p)? {
                b'H' => 1,
                b'M' => 2,
                b'S' => 3,
                _ => return None,
            };
            if slot <= last {
                return None;
            }
            last = slot;
            match slot {
                1 => {
                    f[4] = v;
                    if let Some((fv, fd)) = frac {
                        let x = fv * 3_600_000 / fd;
                        f[5] = x / 60_000;
                        f[6] = x % 60_000 / 1000;
                        f[7] = x % 1000;
                    }
                }
                2 => {
                    f[5] = v;
                    if let Some((fv, fd)) = frac {
                        let x = fv * 60_000 / fd;
                        f[6] = x / 1000;
                        f[7] = x % 1000;
                    }
                }
                _ => {
                    f[6] = v;
                    if let Some((fv, fd)) = frac {
                        f[7] = fv * 1000 / fd;
                    }
                }
            }
            frac_seen = frac.is_some();
            present = true;
            any = true;
            p += 1;
        }
        if !present {
            return None;
        }
    }
    if !any || p != b.len() {
        return None;
    }
    let mut out = [0i64; 8];
    for i in 0..8 {
        out[i] = (if neg { -f[i] } else { f[i] }) as i64;
    }
    Some(out)
}

/// addMonths on a day count with end-of-month clamp, years limited to +-999_999_999.
fn ba_add_months(days: i128, months: i128) -> Option<i128> {
    let (y, m, d) = ba_civil(days);
    let total = ba_fits(ba_fits(y * 12 + m - 1)? + months)?;
    let ny = total.div_euclid(12);
    let nm = total.rem_euclid(12) + 1;
    if !(-BA_MAX_YEAR..=BA_MAX_YEAR).contains(&ny) {
        return None;
    }
    Some(ba_days(ny, nm, d.min(ba_dim(ny, nm))))
}

fn ba_add_dur(ms: i64, f: [i64; 8]) -> Option<i64> {
    let f = f.map(|v| v as i128);
    let ms = ms as i128;
    let days = ms.div_euclid(BA_DAY);
    let tod = ms.rem_euclid(BA_DAY);
    let months = ba_fits(ba_fits(f[0] * 12)? + f[1])?;
    let d1 = ba_add_months(days, months)?;
    let total_days = ba_fits(ba_fits(f[2] * 7)? + f[3])?;
    let target = ba_fits(d1 + total_days)?;
    let base = ba_fits(target * BA_DAY + tod)?;
    let hm = ba_fits(ba_fits(f[4] * 3_600_000)? + ba_fits(f[5] * 60_000)?)?;
    let t = ba_fits(ba_fits(hm + ba_fits(f[6] * 1000)?)? + f[7])?;
    ba_fits(base + t).map(|v| v as i64)
}

const BA_SRC: &str = r#"
import { Log } from "host:log";
import {
  Date, DateTime, Duration, civilFromDays, daysFromCivil, fromEpochMs, parseDate,
  parseDateTime, parseDuration, formatDuration, addDuration
} from "std/date";
import { I64_MIN } from "std/math";

@host export function pdt(s: string): i64 {
  const r = parseDateTime(s);
  switch (r.kind) {
    case "ok": return r.value.toEpochMs();
    case "err": return I64_MIN;
  }
}

@host export function pdt_ok(s: string): i32 {
  const r = parseDateTime(s);
  switch (r.kind) {
    case "ok": return 1;
    case "err": return 0;
  }
}

@host export function pd(s: string): i64 {
  const r = parseDate(s);
  switch (r.kind) {
    case "ok": return r.value.toDays();
    case "err": return I64_MIN;
  }
}

@host export function fmt_dt_is(ms: i64, want: string): i32 {
  return fromEpochMs(ms).toISOString().equals(want) ? 1 : 0;
}

// 0 = format/parse round trip exact and hashes agree.
@host export function dt_rt(ms: i64): i32 {
  const dt = fromEpochMs(ms);
  const r = parseDateTime(dt.toISOString());
  switch (r.kind) {
    case "ok":
      if (!r.value.equals(dt)) { return 1; }
      if (r.value.hash() !== dt.hash()) { return 2; }
      return 0;
    case "err":
      return 3;
  }
}

// 0 = civil date of `days` survives toISOString/parseDate and the hash agrees.
@host export function date_rt(days: i64): i32 {
  const c = civilFromDays(days);
  switch (c.kind) {
    case "ok": {
      const r = parseDate(c.value.toISOString());
      switch (r.kind) {
        case "ok":
          if (!r.value.equals(c.value)) { return 1; }
          if (r.value.hash() !== c.value.hash()) { return 2; }
          if (r.value.compare(c.value) !== 0) { return 4; }
          return 0;
        case "err":
          return 3;
      }
    }
    case "err":
      return 5;
  }
}

// y << 16 | m << 8 | d, or I64_MIN.
@host export function civ(days: i64): i64 {
  const r = civilFromDays(days);
  switch (r.kind) {
    case "ok":
      return ((r.value.year() as i64) << 16i64) | ((r.value.month() as i64) << 8i64) | (r.value.day() as i64);
    case "err":
      return I64_MIN;
  }
}

@host export function dow_doy(days: i64): i32 {
  const r = civilFromDays(days);
  switch (r.kind) {
    case "ok": return r.value.dayOfWeek() * 1000 + r.value.dayOfYear();
    case "err": return -1;
  }
}

@host export function dt_dow_doy(ms: i64): i32 {
  const dt = fromEpochMs(ms);
  return dt.dayOfWeek() * 1000 + dt.dayOfYear();
}

@host export function dfc(y: i32, m: i32, d: i32): i64 {
  const r = daysFromCivil(y, m, d);
  switch (r.kind) {
    case "ok": return r.value;
    case "err": return I64_MIN;
  }
}

// op: 0 addDays, 1 addMonths, 2 addYears on the Date of `days`; result day count or I64_MIN.
@host export function date_add(op: i32, days: i64, n: i64): i64 {
  const c = civilFromDays(days);
  switch (c.kind) {
    case "ok": {
      let r = c.value.addDays(n);
      if (op === 1) {
        r = c.value.addMonths(n);
      } else if (op === 2) {
        r = c.value.addYears(n);
      }
      switch (r.kind) {
        case "ok": return r.value.toDays();
        case "err": return I64_MIN;
      }
    }
    case "err":
      return I64_MIN;
  }
}

// op: 0 ms, 1 s, 2 min, 3 h, 4 days, 5 months, 6 years, 7 diffMs; result or I64_MIN.
@host export function dt_op(op: i32, ms: i64, n: i64): i64 {
  const dt = fromEpochMs(ms);
  let r = dt.addMilliseconds(n);
  if (op === 1) {
    r = dt.addSeconds(n);
  } else if (op === 2) {
    r = dt.addMinutes(n);
  } else if (op === 3) {
    r = dt.addHours(n);
  } else if (op === 4) {
    r = dt.addDays(n);
  } else if (op === 5) {
    r = dt.addMonths(n);
  } else if (op === 6) {
    r = dt.addYears(n);
  } else if (op === 7) {
    const d = dt.diffMs(fromEpochMs(n));
    switch (d.kind) {
      case "ok": return d.value;
      case "err": return I64_MIN;
    }
  }
  switch (r.kind) {
    case "ok": return r.value.toEpochMs();
    case "err": return I64_MIN;
  }
}

@host export function dur_ok(s: string): i32 {
  const r = parseDuration(s);
  switch (r.kind) {
    case "ok": return 1;
    case "err": return 0;
  }
}

function field(d: Duration, idx: i32): i64 {
  switch (idx) {
    case 0: return d.years;
    case 1: return d.months;
    case 2: return d.weeks;
    case 3: return d.days;
    case 4: return d.hours;
    case 5: return d.minutes;
    case 6: return d.seconds;
    default: return d.milliseconds;
  }
}

@host export function dur_field(idx: i32, s: string): i64 {
  const r = parseDuration(s);
  switch (r.kind) {
    case "ok": return field(r.value, idx);
    case "err": return I64_MIN;
  }
}

// 0 = parse(format(parse(s))) equals parse(s) with the same hash; 1 differs; 2 unparseable; 9 s invalid.
@host export function dur_rt(s: string): i32 {
  const r = parseDuration(s);
  switch (r.kind) {
    case "ok": {
      const again = parseDuration(formatDuration(r.value));
      switch (again.kind) {
        case "ok":
          if (!again.value.equals(r.value)) { return 1; }
          if (again.value.hash() !== r.value.hash()) { return 3; }
          return 0;
        case "err": return 2;
      }
    }
    case "err": return 9;
  }
}

@host export function add_dur(ms: i64, s: string): i64 {
  const r = parseDuration(s);
  switch (r.kind) {
    case "ok": {
      const a = addDuration(fromEpochMs(ms), r.value);
      switch (a.kind) {
        case "ok": return a.value.toEpochMs();
        case "err": return I64_MIN;
      }
    }
    case "err": return I64_MIN;
  }
}

export function main(log: Log): void {
  log.write(2, "ready");
}
"#;

struct BaRng(u64);
impl BaRng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
    fn range(&mut self, lo: i128, hi: i128) -> i128 {
        lo + (self.next() as u128 % ((hi - lo + 1) as u128)) as i128
    }
    /// An i64 biased towards the interesting extremes.
    fn wild_i64(&mut self) -> i64 {
        match self.below(8) {
            0 => i64::MAX - self.below(100_000_000_000) as i64,
            1 => i64::MIN + self.below(100_000_000_000) as i64,
            2 => self.next() as i64,
            3 => (self.next() as i64) >> self.below(63),
            4 => self.range(-1000, 1000) as i64,
            5 => [i64::MIN, i64::MAX, i64::MIN + 1, i64::MAX - 1, 0, -1, 1][self.below(7) as usize],
            _ => self.range(-63_000_000_000_000, 253_402_300_800_000) as i64,
        }
    }
    fn wild_year(&mut self) -> i128 {
        match self.below(6) {
            0 => self.range(0, 9999),
            1 => self.range(-999_999, 999_999),
            2 => self.range(-999_999_999, 999_999_999),
            3 => self.range(-292_275_056, -292_275_054),
            4 => self.range(292_278_993, 292_278_995),
            _ => [
                0,
                -1,
                1,
                9999,
                10_000,
                -999_999,
                999_999,
                1_000_000,
                -1_000_000,
                999_999_999,
                -999_999_999,
            ][self.below(11) as usize],
        }
    }
}

fn ba_prog() -> Prog {
    // Default limits on purpose: one date call must fit the ordinary per-call budget.
    Prog::from_wasm_limits(common::compile(BA_SRC), Limits::default())
}

fn ba_i64(v: Vec<Value>) -> i64 {
    match v.as_slice() {
        [Value::I64(x)] => *x,
        other => panic!("expected one i64, got {other:?}"),
    }
}

fn ba_i32(v: Vec<Value>) -> i32 {
    match v.as_slice() {
        [Value::I32(x)] => *x,
        other => panic!("expected one i32, got {other:?}"),
    }
}

fn ba_str(s: &str) -> Value {
    Value::Str(s.to_string())
}

fn ba_gen_dt_string(r: &mut BaRng) -> String {
    let y = r.wild_year();
    let y_s = if r.below(10) == 0 {
        // Off-grammar year widths.
        let w = r.range(1, 11) as u32;
        let sign = ["", "+", "-"][r.below(3) as usize];
        format!(
            "{sign}{:0w$}",
            y.unsigned_abs() % 10u128.pow(w),
            w = w as usize
        )
    } else {
        ba_fmt_year(y)
    };
    let m = if r.below(20) == 0 {
        r.range(0, 13)
    } else {
        r.range(1, 12)
    };
    let d = if r.below(20) == 0 {
        r.range(0, 32)
    } else {
        r.range(1, 31)
    };
    let hh = if r.below(20) == 0 {
        r.range(23, 25)
    } else {
        r.range(0, 23)
    };
    let mi = if r.below(20) == 0 {
        r.range(59, 60)
    } else {
        r.range(0, 59)
    };
    let ss = if r.below(20) == 0 {
        r.range(59, 61)
    } else {
        r.range(0, 59)
    };
    let t = ["T", "t"][r.below(2) as usize];
    let mut s = format!("{y_s}-{m:02}-{d:02}{t}{hh:02}:{mi:02}:{ss:02}");
    if r.below(2) == 0 {
        let n = r.range(0, 14) as usize;
        s.push('.');
        for _ in 0..n {
            s.push((b'0' + r.below(10) as u8) as char);
        }
    }
    match r.below(4) {
        0 => s.push('Z'),
        1 => s.push('z'),
        _ => {
            let sign = ["+", "-"][r.below(2) as usize];
            let oh = if r.below(10) == 0 {
                r.range(23, 25)
            } else {
                r.range(0, 14)
            };
            let om = if r.below(10) == 0 {
                r.range(59, 60)
            } else {
                [0, 30, 45][r.below(3) as usize]
            };
            let colon = if r.below(2) == 0 { ":" } else { "" };
            s.push_str(&format!("{sign}{oh:02}{colon}{om:02}"));
        }
    }
    s
}

const BA_NOISE: [&str; 22] = [
    "0", "9", "-", "+", ":", "T", "t", "Z", "z", ".", ",", " ", "P", "Y", "M", "W", "D", "H", "S",
    "\u{0663}", "\u{00e9}", "\u{ff11}",
];

fn ba_mutate(r: &mut BaRng, s: &str) -> String {
    let mut chars: Vec<String> = s.chars().map(|c| c.to_string()).collect();
    for _ in 0..=r.below(3) {
        let at = if chars.is_empty() {
            0
        } else {
            r.below(chars.len() as u64 + 1) as usize
        };
        match r.below(4) {
            0 if at < chars.len() => {
                chars.remove(at);
            }
            1 => chars.truncate(at),
            2 if at < chars.len() => {
                chars[at] = BA_NOISE[r.below(BA_NOISE.len() as u64) as usize].to_string()
            }
            _ => chars.insert(
                at,
                BA_NOISE[r.below(BA_NOISE.len() as u64) as usize].to_string(),
            ),
        }
    }
    chars.concat()
}

fn ba_check_dt(p: &mut Prog, s: &str) {
    let want = ba_parse_dt(s);
    let ok = ba_i32(p.call("pdt_ok", &[ba_str(s)]));
    let got = ba_i64(p.call("pdt", &[ba_str(s)]));
    match want {
        Some(v) => {
            assert_eq!(ok, 1, "parseDateTime rejected valid {s:?} (want {v})");
            assert_eq!(got, v, "parseDateTime({s:?})");
        }
        None => assert_eq!(ok, 0, "parseDateTime accepted invalid {s:?} as {got}"),
    }
    let want_d = ba_parse_date(s).map(|d| d as i64).unwrap_or(i64::MIN);
    assert_eq!(
        ba_i64(p.call("pd", &[ba_str(s)])),
        want_d,
        "parseDate({s:?})"
    );
}

#[test]
fn ba_datetime_parse_differential_and_mutation_fuzz() {
    let mut p = ba_prog();
    let mut r = BaRng(fuzz_seed::seed("std_date_ba_parse", 0xba5e_da7e_0000_0002) | 1);
    for _ in 0..1500 {
        let s = ba_gen_dt_string(&mut r);
        ba_check_dt(&mut p, &s);
        let m = ba_mutate(&mut r, &s);
        ba_check_dt(&mut p, &m);
        let d = s.split(['T', 't']).next().unwrap_or("").to_string();
        ba_check_dt(&mut p, &d);
        let dm = ba_mutate(&mut r, &d);
        ba_check_dt(&mut p, &dm);
    }
    for s in [
        "",
        "2",
        "2024-01-0",
        "2024-01-01T",
        "2024-01-01T00:00:00",
        "2024-01-01T00:00:00+05",
        "2024-01-01T00:00:00+05:",
        "2024-01-01T00:00:00+05:3",
        "-0000-01-01",
        "+2024-01-01",
        "-000000-01-01",
        "+000000-01-01",
        "-0000000-01-01",
        "+0000000002-01-01",
        "+9999999999-01-01",
        "-2147483648-01-01",
        "+1000000000-01-01",
        "2024-01-01T24:00:00Z",
        "2024-12-31T23:59:60Z",
        "2024-01-01T00:00:00+24:00",
        "2024-01-01T00:00:00-23:59",
        "2024-01-01T00:00:00.0000000000000Z",
        "\u{0662}024-01-01",
        "2024-01-01T00:00:00Z\u{0}",
        "+",
        // Year of I64_MAX / I64_MIN, with offsets that keep the UTC instant in range.
        "+292278994-08-17T07:12:55.807Z",
        "+292278994-08-17T08:12:55.807+01:00",
        "+292278994-08-17T08:12:55.808+01:00",
        "-292275055-05-16T16:47:04.192Z",
        "-292275055-05-16T15:47:04.192-01:00",
        "-292275055-05-16T15:47:04.191-01:00",
    ] {
        ba_check_dt(&mut p, s);
    }
    p.finish();
}

#[test]
fn ba_format_round_trip_and_calendar_whole_range() {
    let mut p = ba_prog();
    let mut r = BaRng(fuzz_seed::seed("std_date_ba_range", 0xba5e_da7e_0000_0003) | 1);
    let mut ms_samples: Vec<i64> = vec![i64::MIN, i64::MAX, i64::MIN + 1, i64::MAX - 1, 0, -1];
    for _ in 0..2000 {
        ms_samples.push(r.wild_i64());
    }
    for &ms in &ms_samples {
        let want = ba_fmt_dt(ms);
        assert_eq!(
            ba_i32(p.call("fmt_dt_is", &[Value::I64(ms), ba_str(&want)])),
            1,
            "toISOString({ms}) != {want}"
        );
        assert_eq!(
            ba_i32(p.call("dt_rt", &[Value::I64(ms)])),
            0,
            "parse(format) round trip at ms={ms} ({want})"
        );
        let days = (ms as i128).div_euclid(BA_DAY);
        let (y, _, _) = ba_civil(days);
        let want_dd = ba_weekday(days) * 1000 + (days - ba_days(y, 1, 1) + 1);
        assert_eq!(
            ba_i32(p.call("dt_dow_doy", &[Value::I64(ms)])) as i128,
            want_dd,
            "DateTime dow/doy at ms={ms}"
        );
    }
    // Day counts over the whole Date range (+-999_999_999 years, about +-3.65e11 days) and past it.
    let lo = ba_days(-BA_MAX_YEAR, 1, 1);
    let hi = ba_days(BA_MAX_YEAR, 12, 31);
    let mut day_samples: Vec<i128> = vec![
        lo,
        hi,
        lo - 1,
        hi + 1,
        0,
        -1,
        -719_528,
        -719_529,
        400_000_000_000,
        -400_000_000_001,
    ];
    for _ in 0..2000 {
        day_samples.push(match r.below(3) {
            0 => r.range(lo, hi),
            1 => r.range(-3_000_000, 3_000_000),
            _ => r.range(-450_000_000_000, 450_000_000_000),
        });
    }
    for &days in &day_samples {
        let in_range = days >= lo && days <= hi;
        let got = ba_i64(p.call("civ", &[Value::I64(days as i64)]));
        if !in_range {
            assert_eq!(
                got,
                i64::MIN,
                "civilFromDays({days}) out of Date range must be Err"
            );
            continue;
        }
        let (y, m, d) = ba_civil(days);
        assert_eq!(
            got as i128,
            (y << 16) | (m << 8) | d,
            "civilFromDays({days}) want {y}-{m}-{d}"
        );
        let want_dd = ba_weekday(days) * 1000 + (days - ba_days(y, 1, 1) + 1);
        assert_eq!(
            ba_i32(p.call("dow_doy", &[Value::I64(days as i64)])) as i128,
            want_dd,
            "dow/doy of {y}-{m}-{d}"
        );
        assert_eq!(
            ba_i64(p.call(
                "dfc",
                &[
                    Value::I32(y as i32),
                    Value::I32(m as i32),
                    Value::I32(d as i32)
                ]
            )) as i128,
            days,
            "daysFromCivil({y}, {m}, {d})"
        );
        assert_eq!(
            ba_i32(p.call("date_rt", &[Value::I64(days as i64)])),
            0,
            "Date ISO round trip of {y}-{m}-{d}"
        );
    }
    p.finish();
}

#[test]
fn ba_arithmetic_extremes_never_trap_and_match_reference() {
    let mut p = ba_prog();
    let mut r = BaRng(fuzz_seed::seed("std_date_ba_arith", 0xba5e_da7e_0000_0004) | 1);
    let lo = ba_days(-BA_MAX_YEAR, 1, 1);
    let hi = ba_days(BA_MAX_YEAR, 12, 31);
    for _ in 0..1500 {
        let days = if r.below(4) == 0 {
            [lo, hi, 0][r.below(3) as usize]
        } else {
            r.range(lo, hi)
        };
        let n_wild = r.wild_i64();
        let n_small = r.range(-30_000_000_000, 30_000_000_000) as i64;
        for n in [n_wild, n_small] {
            let n128 = n as i128;
            let want_add_days = ba_fits(days + n128).filter(|t| *t >= lo && *t <= hi);
            let want_months = ba_add_months(days, n128);
            let want_years = ba_fits(n128 * 12).and_then(|mm| ba_add_months(days, mm));
            for (op, want) in [(0, want_add_days), (1, want_months), (2, want_years)] {
                let got = ba_i64(p.call(
                    "date_add",
                    &[Value::I32(op), Value::I64(days as i64), Value::I64(n)],
                ));
                assert_eq!(
                    got as i128,
                    want.unwrap_or(i64::MIN as i128),
                    "date op {op} on day {days} with n={n}"
                );
            }
        }
        let ms = r.wild_i64();
        let msi = ms as i128;
        for op in 0..8i32 {
            let n = if r.below(2) == 0 {
                r.wild_i64()
            } else {
                r.range(-1_000_000, 1_000_000) as i64
            };
            let n128 = n as i128;
            let unit = [1i128, 1000, 60_000, 3_600_000, BA_DAY][op.min(4) as usize];
            let want = match op {
                0..=4 => ba_fits(n128 * unit).and_then(|d| ba_fits(msi + d)),
                5 | 6 => {
                    let months = if op == 5 {
                        Some(n128)
                    } else {
                        ba_fits(n128 * 12)
                    };
                    months
                        .and_then(|mm| ba_add_months(msi.div_euclid(BA_DAY), mm))
                        .and_then(|d| ba_fits(d * BA_DAY + msi.rem_euclid(BA_DAY)))
                }
                _ => ba_fits(msi - n128),
            };
            let got = ba_i64(p.call("dt_op", &[Value::I32(op), Value::I64(ms), Value::I64(n)]));
            if want == Some(i64::MIN as i128) {
                continue;
            }
            assert_eq!(
                got as i128,
                want.unwrap_or(i64::MIN as i128),
                "DateTime op {op} on ms={ms} with n={n}"
            );
        }
    }
    p.finish();
}

fn ba_gen_dur(r: &mut BaRng) -> String {
    let mut s = String::from(["", "-", "+"][r.below(3) as usize]);
    s.push('P');
    let num = |r: &mut BaRng| -> String {
        match r.below(6) {
            0 => format!("{}", r.below(10)),
            1 => format!("{}", r.below(100_000)),
            2 => {
                let sh = r.below(64);
                format!("{}", r.next() >> sh)
            }
            3 => format!("{}", i64::MAX),
            4 => "9223372036854775808".to_string(),
            _ => format!("{}", r.below(1000)),
        }
    };
    for u in ["Y", "M", "W", "D"] {
        if r.below(3) == 0 {
            s.push_str(&num(r));
            s.push_str(u);
        }
    }
    if r.below(2) == 0 {
        s.push('T');
        for u in ["H", "M", "S"] {
            if r.below(2) == 0 {
                s.push_str(&num(r));
                if r.below(4) == 0 {
                    s.push(['.', ','][r.below(2) as usize]);
                    for _ in 0..r.range(1, 12) {
                        s.push((b'0' + r.below(10) as u8) as char);
                    }
                }
                s.push_str(u);
            }
        }
    }
    s
}

#[test]
fn ba_duration_parse_add_and_round_trip_fuzz() {
    let mut p = ba_prog();
    let mut r = BaRng(fuzz_seed::seed("std_date_ba_duration", 0xba5e_da7e_0000_0005) | 1);
    let fixed = [
        "P",
        "PT",
        "-P",
        "+P",
        "P1Y2W",
        "P1W1D",
        "PT0S",
        "-PT0S",
        "P1YT",
        "PT1.5H",
        "PT1,5M",
        "PT0.0001S",
        "PT1.5H30M",
        "PT1.S",
        "PT.5S",
        "P1.5D",
        "P9223372036854775807Y",
        "P9223372036854775808Y",
        "-P9223372036854775807D",
        "PT9223372036854775807.999999999999S",
        "pT1S",
        "P1y",
        "P1Y1Y",
        "PT1M1H",
        "P\u{0661}D",
        "PT1H\u{0}",
        "P00000000000000000000000000001D",
    ];
    let mut inputs: Vec<String> = fixed.iter().map(|s| s.to_string()).collect();
    for _ in 0..1200 {
        let s = ba_gen_dur(&mut r);
        let m = ba_mutate(&mut r, &s);
        inputs.push(s);
        inputs.push(m);
    }
    for s in &inputs {
        let want = ba_parse_dur(s);
        let ok = ba_i32(p.call("dur_ok", &[ba_str(s)]));
        match want {
            None => assert_eq!(ok, 0, "parseDuration accepted invalid {s:?}"),
            Some(f) => {
                assert_eq!(ok, 1, "parseDuration rejected valid {s:?}");
                for (i, want_f) in f.iter().enumerate() {
                    let got = ba_i64(p.call("dur_field", &[Value::I32(i as i32), ba_str(s)]));
                    assert_eq!(got, *want_f, "parseDuration({s:?}) field {i}");
                }
                // Parsed values share one sign, so format must round-trip unless
                // seconds + milliseconds overflow when folded (documented limitation).
                let folds = ba_fits(f[6] as i128 * 1000 + f[7] as i128).is_some();
                if folds {
                    assert_eq!(
                        ba_i32(p.call("dur_rt", &[ba_str(s)])),
                        0,
                        "formatDuration round trip of {s:?} ({f:?})"
                    );
                }
                for _ in 0..2 {
                    let ms = r.wild_i64();
                    let got = ba_i64(p.call("add_dur", &[Value::I64(ms), ba_str(s)]));
                    let want_a = ba_add_dur(ms, f);
                    if want_a == Some(i64::MIN) {
                        continue;
                    }
                    assert_eq!(got, want_a.unwrap_or(i64::MIN), "addDuration({ms}, {s:?})");
                }
            }
        }
    }
    p.finish();
}

#[test]
fn ba_single_call_fuel_is_linear_and_within_default_budget() {
    let mut p = ba_prog();
    let fuel = |p: &mut Prog, f: &str, s: &str| -> u64 {
        p.call(f, &[ba_str(s)]);
        p.rt.last_fuel_used()
    };
    let frac = |n: usize| format!("2024-01-01T00:00:00.{}Z", "7".repeat(n));
    let f1k = fuel(&mut p, "pdt", &frac(100));
    let f100k = fuel(&mut p, "pdt", &frac(4000));
    assert!(
        f100k < f1k * 80,
        "fraction parse is not linear: 100 digits {f1k}, 4000 digits {f100k}"
    );
    let d1k = fuel(&mut p, "dur_ok", &format!("PT1.{}S", "7".repeat(100)));
    let d100k = fuel(&mut p, "dur_ok", &format!("PT1.{}S", "7".repeat(4000)));
    assert!(
        d100k < d1k * 80,
        "duration fraction parse is not linear: {d1k} vs {d100k}"
    );
    let z1k = fuel(&mut p, "dur_ok", &format!("P{}1D", "0".repeat(100)));
    let z100k = fuel(&mut p, "dur_ok", &format!("P{}1D", "0".repeat(4000)));
    assert!(
        z100k < z1k * 80,
        "leading-zero parse is not linear: {z1k} vs {z100k}"
    );
    let typical = fuel(&mut p, "pdt", "+292278994-08-17T07:12:55.807+00:00");
    p.call("dt_rt", &[Value::I64(i64::MIN)]);
    let rt = p.rt.last_fuel_used();
    eprintln!(
        "[ba-fuel] frac 100={f1k} 4000={f100k}; dur frac 100={d1k} 4000={d100k}; zeros 100={z1k} 4000={z100k}; parse={typical}; format+parse I64_MIN={rt}"
    );
    assert!(
        typical < 100_000 && rt < 100_000,
        "a single ordinary call costs too much: parse {typical}, round trip {rt}"
    );
    p.finish();
}

/// BA-3..BA-5: `formatDuration` output that ISO 8601 cannot express is documented, not silent:
/// mixed signs, a field equal to I64_MIN, and seconds + milliseconds that overflow when folded
/// do not parse back; non-normalised milliseconds parse back as different (equivalent) fields.
#[test]
fn ba_duration_format_limits_are_pinned() {
    let src = r#"
import { Log } from "host:log";
import { duration, formatDuration, parseDuration } from "std/date";
import { isErr } from "std/result";
import { I64_MIN, I64_MAX } from "std/math";

export function main(log: Log): void {
  const mixed = formatDuration(duration(1, 0, 0, -1));
  const minY = formatDuration(duration(I64_MIN));
  const huge = formatDuration(duration(0, 0, 0, 0, 0, 0, I64_MAX, 1));
  const loose = duration(0, 0, 0, 0, 0, 0, 1, 1500);
  const back = parseDuration(formatDuration(loose));
  switch (back.kind) {
    case "ok":
      log.write(2, `${formatDuration(loose)},${back.value.seconds},${back.value.milliseconds},${back.value.equals(loose)}`);
    case "err":
      log.write(2, "err");
  }
  log.write(2, `${mixed},${isErr(parseDuration(mixed))}`);
  log.write(2, `${minY},${isErr(parseDuration(minY))}`);
  log.write(2, `${huge},${isErr(parseDuration(huge))}`);
}
"#;
    run_log(
        src,
        &[
            "PT2.5S,2,500,false",
            "P1Y-1D,true",
            "-P9223372036854775808Y,true",
            "PT9223372036854775807S1ms,true",
        ],
    );
}

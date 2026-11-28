import { describe, expect, it } from "vitest";
import { toIcs } from "./io";
import { Ev, dueReminders, emptyOpen, normalizeOpen, occurrences, parseYmd, ymd } from "./model";

const ev = (over: Partial<Ev>): Ev => ({ id: "e1", title: "Gymnastik", date: "2026-11-02", time: "", place: "", note: "", rep: "weekly", rem: -1, cat: "c", ...over });
const days = (e: Ev, from = "2026-11-01", to = "2026-12-31") => occurrences([e], [], parseYmd(from), parseYmd(to)).map((o) => ymd(o.date));

describe("an end date for repeats", () => {
  it("stops a weekly appointment after that day, the day itself included", () => {
    expect(days(ev({ until: "2026-11-16" }))).toEqual(["2026-11-02", "2026-11-09", "2026-11-16"]);
  });

  it("works for monthly and yearly repeats too", () => {
    expect(days(ev({ rep: "monthly", until: "2027-01-01" }), "2026-11-01", "2027-06-30")).toEqual(["2026-11-02", "2026-12-02"]);
    expect(days(ev({ rep: "yearly", until: "2028-12-31" }), "2026-01-01", "2031-12-31")).toEqual(["2026-11-02", "2027-11-02", "2028-11-02"]);
  });
});

describe("deleting single repetitions", () => {
  it("leaves out the listed days only", () => {
    expect(days(ev({ skip: ["2026-11-09", "2026-11-23"] }), "2026-11-01", "2026-11-30")).toEqual(["2026-11-02", "2026-11-16", "2026-11-30"]);
  });

  it("removes their reminders as well", () => {
    const e = ev({ date: "2026-11-02", time: "10:00", rem: 60 });
    const now = new Date(2026, 10, 9, 9, 30);
    expect(dueReminders({ ...emptyOpen(), events: [e] }, now)).toHaveLength(1);
    expect(dueReminders({ ...emptyOpen(), events: [{ ...e, skip: ["2026-11-09"] }] }, now)).toHaveLength(0);
  });
});

describe("appointments without the new fields", () => {
  it("repeat forever, exactly as before", () => {
    expect(days(ev({}), "2026-11-01", "2026-11-30")).toEqual(["2026-11-02", "2026-11-09", "2026-11-16", "2026-11-23", "2026-11-30"]);
  });

  it("load without gaining the fields", () => {
    const old = JSON.parse(JSON.stringify({ ...emptyOpen(), events: [ev({})] }));
    const e = normalizeOpen(old).events[0];
    expect("until" in e).toBe(false);
    expect("skip" in e).toBe(false);
  });

  it("keep both fields through loading and saving", () => {
    const data = { ...emptyOpen(), events: [ev({ until: "2027-01-01", skip: ["2026-11-09"] })] };
    const e = normalizeOpen(JSON.parse(JSON.stringify(data))).events[0];
    expect([e.until, e.skip]).toEqual(["2027-01-01", ["2026-11-09"]]);
  });

  it("ignore odd values instead of failing", () => {
    const odd = ev({ until: 5 as unknown as string, skip: "2026-11-09" as unknown as string[] });
    expect(days(odd, "2026-11-01", "2026-11-10")).toEqual(["2026-11-02", "2026-11-09"]);
    // a one-off appointment ignores both
    expect(days(ev({ rep: "", until: "2026-01-01", skip: ["2026-11-02"] }))).toEqual(["2026-11-02"]);
  });
});

describe("exporting repeats to other calendars", () => {
  it("writes the end and the deleted days as UNTIL and EXDATE", () => {
    const allDay = toIcs([ev({ until: "2026-12-31", skip: ["2026-11-09", "2026-11-16"] })]);
    expect(allDay).toContain("RRULE:FREQ=WEEKLY;UNTIL=20261231\r\n");
    expect(allDay).toContain("EXDATE;VALUE=DATE:20261109,20261116\r\n");
    const timed = toIcs([ev({ time: "09:30", until: "2026-12-31", skip: ["2026-11-09"] })]);
    expect(timed).toContain("RRULE:FREQ=WEEKLY;UNTIL=20261231T235959\r\n");
    expect(timed).toContain("EXDATE:20261109T093000\r\n");
  });

  it("writes the same as before for appointments without them", () => {
    const ics = toIcs([ev({})]);
    expect(ics).toContain("RRULE:FREQ=WEEKLY\r\n");
    expect(ics).not.toMatch(/UNTIL|EXDATE/);
  });
});

// @vitest-environment happy-dom
import { describe, expect, it } from "vitest";
import { readIcs, toIcs } from "./io";
import { Ev, occurrences, parseYmd, ymd } from "./model";
import { icsReport, newEvents } from "./views/settings";

const cal = (...events: string[][]) => ["BEGIN:VCALENDAR", ...events.flatMap((e) => ["BEGIN:VEVENT", ...e, "END:VEVENT"]), "END:VCALENDAR"].join("\r\n");
const days = (e: Ev, from: string, to: string) => occurrences([e], [], parseYmd(from), parseYmd(to)).map((o) => ymd(o.date));

describe("repeats from other calendars", () => {
  it("take over an end date (UNTIL), for all-day and timed appointments", () => {
    const { events, inexact } = readIcs(
      cal(
        ["SUMMARY:Kurs", "DTSTART;VALUE=DATE:20261102", "RRULE:FREQ=WEEKLY;UNTIL=20261116"],
        ["SUMMARY:Chor", "DTSTART:20261102T190000", "RRULE:FREQ=WEEKLY;UNTIL=20261116T190000"],
      ),
      "c",
    );
    expect(events.map((e) => e.until)).toEqual(["2026-11-16", "2026-11-16"]);
    expect(inexact).toEqual([]);
  });

  it("turn a number of times (COUNT) into the day of the last one", () => {
    const [e] = readIcs(cal(["SUMMARY:Physio", "DTSTART:20261103T090000", "RRULE:FREQ=WEEKLY;COUNT=4"]), "c").events;
    expect(e.until).toBe("2026-11-24");
    expect(days(e, "2026-11-01", "2026-12-31")).toEqual(["2026-11-03", "2026-11-10", "2026-11-17", "2026-11-24"]);
    const [m] = readIcs(cal(["SUMMARY:Miete", "DTSTART;VALUE=DATE:20260131", "RRULE:FREQ=MONTHLY;COUNT=3"]), "c").events;
    expect(m.until).toBe("2026-03-31");
  });

  it("leave out deleted days (EXDATE), however they are written", () => {
    const [e] = readIcs(
      cal(["SUMMARY:Yoga", "DTSTART:20261102T180000", "RRULE:FREQ=WEEKLY", "EXDATE:20261109T180000,20261116T180000", "EXDATE;VALUE=DATE:20261123"]),
      "c",
    ).events;
    expect(e.skip).toEqual(["2026-11-09", "2026-11-16", "2026-11-23"]);
    expect(days(e, "2026-11-01", "2026-11-30")).toEqual(["2026-11-02", "2026-11-30"]);
  });

  it("move a single repetition without showing it twice (RECURRENCE-ID)", () => {
    const { events } = readIcs(
      cal(
        ["UID:abc", "SUMMARY:Stammtisch", "DTSTART:20261105T190000", "RRULE:FREQ=WEEKLY"],
        ["UID:abc", "RECURRENCE-ID:20261112T190000", "SUMMARY:Stammtisch", "DTSTART:20261113T200000"],
      ),
      "c",
    );
    expect(events).toHaveLength(2);
    expect(events[0].skip).toEqual(["2026-11-12"]);
    expect(events[1]).toMatchObject({ date: "2026-11-13", time: "20:00", rep: "" });
  });

  it("name what Orga-Neo cannot repeat instead of dropping it silently", () => {
    const { events, inexact } = readIcs(
      cal(
        ["SUMMARY:Alle zwei Wochen", "DTSTART:20260105T080000", "RRULE:FREQ=WEEKLY;INTERVAL=2"],
        ["SUMMARY:Mo und Mi", "DTSTART:20260105T080000", "RRULE:FREQ=WEEKLY;BYDAY=MO,WE"],
        ["SUMMARY:Zweiter Dienstag", "DTSTART:20260113T080000", "RRULE:FREQ=MONTHLY;BYDAY=2TU"],
        ["SUMMARY:Täglich", "DTSTART:20260105T080000", "RRULE:FREQ=DAILY"],
        ["SUMMARY:Montags", "DTSTART:20260105T080000", "RRULE:FREQ=WEEKLY;BYDAY=MO"],
      ),
      "c",
    );
    expect(inexact.map((e) => e.title)).toEqual(["Alle zwei Wochen", "Mo und Mi", "Zweiter Dienstag", "Täglich"]);
    expect(events.map((e) => e.rep)).toEqual(["", "weekly", "monthly", "", "weekly"]);
  });

  it("come back unchanged from Orga-Neo's own export", () => {
    const src: Ev = { id: "x", title: "Gymnastik", date: "2026-11-02", time: "09:30", place: "", note: "", rep: "weekly", rem: -1, cat: "c", until: "2026-12-28", skip: ["2026-11-09"] };
    const { events, inexact } = readIcs(toIcs([src]), "c");
    expect(events[0]).toMatchObject({ until: "2026-12-28", skip: ["2026-11-09"], rep: "weekly", time: "09:30" });
    expect(inexact).toEqual([]);
  });
});

describe("importing the same file twice", () => {
  const ev = (title: string, date: string, time = ""): Ev => ({ id: title + date, title, date, time, place: "", note: "", rep: "", rem: -1, cat: "c" });

  it("skips appointments already there (same title, date and time)", () => {
    const existing = [ev("Zahnarzt", "2026-11-17", "10:30")];
    const { added, known } = newEvents(existing, [ev("Zahnarzt", "2026-11-17", "10:30"), ev("Zahnarzt", "2026-11-17", "11:00"), ev("Kino", "2026-11-20"), ev("Kino", "2026-11-20")]);
    expect(added.map((e) => e.title + e.time)).toEqual(["Zahnarzt11:00", "Kino"]);
    expect(known).toBe(2);
  });

  it("says what happened in one plain notice", () => {
    expect(icsReport(3, 0, [])).toBe("3 Termine importiert.");
    expect(icsReport(1, 2, [])).toBe("1 Termin importiert. 2 Termine waren schon vorhanden und wurden übersprungen.");
    expect(icsReport(2, 0, [ev("Yoga", "2026-01-01")])).toMatch(/Bei 1 Termin ließ sich die Wiederholung nicht genau übernehmen.*„Yoga“.*diesen Termin/);
  });
});

use crate::attachments::Attachment;
use crate::crosscheck::CrossCheck;
use crate::schedule::ParsedWeek;
use crate::scrape::{Assignment, ClassworkItem, Course};
use chrono::{Datelike, NaiveDate};
use serde_json::Value;
use std::io::Write;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

fn truncate_chars(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        s.chars().take(max).collect()
    }
}

fn format_day_month(day: NaiveDate) -> String {
    format!("{} {} {}", day.format("%a"), day.format("%b"), day.day())
}

fn format_listed_day(day: NaiveDate) -> String {
    format!("{} {}/{}", day.format("%a"), day.month(), day.day())
}

pub fn due_text_on(day: Option<NaiveDate>, raw: &str, today: NaiveDate) -> String {
    let Some(day) = day else {
        return if raw.is_empty() {
            "—".to_string()
        } else {
            raw.to_string()
        };
    };
    let delta = (day - today).num_days();
    let label = format_day_month(day);
    if delta < 0 {
        format!("{} · {}d late", label, -delta)
    } else if delta == 0 {
        format!("{} · today", label)
    } else if delta <= 7 {
        format!("{} · {}d", label, delta)
    } else {
        label
    }
}

pub fn due_text(day: Option<NaiveDate>, raw: &str) -> String {
    due_text_on(day, raw, chrono::Local::now().date_naive())
}

const MAX_CELL_WIDTH: usize = 40;

fn wrap_cell(text: &str, max_width: usize) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    let mut out = Vec::new();
    let mut line = String::new();
    let mut width = 0usize;
    for ch in text.chars() {
        let cw = UnicodeWidthChar::width(ch).unwrap_or(0);
        if width + cw > max_width && width > 0 {
            out.push(std::mem::take(&mut line));
            width = 0;
        }
        line.push(ch);
        width += cw;
    }
    if !line.is_empty() || out.is_empty() {
        out.push(line);
    }
    out
}

fn format_table(headers: &[&str], rows: &[Vec<String>], right_align: Option<usize>) -> String {
    let cols = headers.len();
    if cols == 0 {
        return String::new();
    }
    let wrapped_headers: Vec<Vec<String>> = headers
        .iter()
        .map(|h| wrap_cell(h, MAX_CELL_WIDTH))
        .collect();
    let wrapped_rows: Vec<Vec<Vec<String>>> = rows
        .iter()
        .map(|row| {
            (0..cols)
                .map(|i| wrap_cell(row.get(i).map(String::as_str).unwrap_or(""), MAX_CELL_WIDTH))
                .collect()
        })
        .collect();
    let mut widths: Vec<usize> = vec![0; cols];
    for (i, cell_lines) in wrapped_headers.iter().enumerate() {
        for line in cell_lines {
            widths[i] = widths[i].max(UnicodeWidthStr::width(line.as_str()));
        }
    }
    for row in &wrapped_rows {
        for (i, cell_lines) in row.iter().enumerate() {
            for line in cell_lines {
                widths[i] = widths[i].max(UnicodeWidthStr::width(line.as_str()));
            }
        }
    }
    let mut out = String::new();
    let render_row = |cells: &[Vec<String>], out: &mut String| {
        let height = cells.iter().map(Vec::len).max().unwrap_or(1);
        for line_idx in 0..height {
            let mut line = String::new();
            for (i, width) in widths.iter().enumerate() {
                if i > 0 {
                    line.push_str("  ");
                }
                let cell = cells
                    .get(i)
                    .and_then(|lines| lines.get(line_idx))
                    .map(String::as_str)
                    .unwrap_or("");
                let cell_width = UnicodeWidthStr::width(cell);
                if right_align == Some(i) {
                    for _ in 0..width.saturating_sub(cell_width) {
                        line.push(' ');
                    }
                    line.push_str(cell);
                } else {
                    line.push_str(cell);
                    if i + 1 < cols {
                        for _ in 0..width.saturating_sub(cell_width) {
                            line.push(' ');
                        }
                    }
                }
            }
            out.push_str(line.trim_end());
            out.push('\n');
        }
    };
    render_row(&wrapped_headers, &mut out);
    for row in &wrapped_rows {
        render_row(row, &mut out);
    }
    out
}

fn title_case(s: &str) -> String {
    let mut out = String::new();
    let mut new_word = true;
    for c in s.chars() {
        if c.is_whitespace() {
            out.push(c);
            new_word = true;
        } else if new_word {
            out.extend(c.to_uppercase());
            new_word = false;
        } else {
            out.extend(c.to_lowercase());
        }
    }
    out
}

pub fn render_courses(out: &mut dyn Write, courses: &[Course]) {
    if courses.is_empty() {
        let _ = writeln!(out, "no classes");
        return;
    }
    let rows: Vec<Vec<String>> = courses
        .iter()
        .map(|c| {
            vec![
                c.name.clone(),
                c.section.clone(),
                c.teacher.clone(),
                c.next.clone(),
            ]
        })
        .collect();
    let _ = out.write_all(
        format_table(&["Class", "Section", "Teacher", "Due next"], &rows, None).as_bytes(),
    );
}

fn sorted_assignments(items: &[Assignment]) -> Vec<&Assignment> {
    let mut sorted: Vec<&Assignment> = items.iter().collect();
    sorted.sort_by(|a, b| {
        (a.due.is_none(), a.due, a.title.to_lowercase()).cmp(&(
            b.due.is_none(),
            b.due,
            b.title.to_lowercase(),
        ))
    });
    sorted
}

pub fn render_assignments(out: &mut dyn Write, items: &[Assignment], title: &str, show_due: bool) {
    let _ = writeln!(out, "{}", title);
    if items.is_empty() {
        let _ = writeln!(out, "nothing here");
        return;
    }
    let mut rows: Vec<Vec<String>> = Vec::new();
    for a in sorted_assignments(items) {
        let mut row = Vec::new();
        if show_due {
            row.push(due_text(a.due, &a.due_text));
        }
        row.push(a.title.clone());
        row.push(a.course.clone());
        row.push(a.points.clone());
        rows.push(row);
    }
    let headers: Vec<&str> = if show_due {
        vec!["Due", "Assignment", "Class", "Points"]
    } else {
        vec!["Assignment", "Class", "Points"]
    };
    let points_col = headers.len() - 1;
    let _ = out.write_all(format_table(&headers, &rows, Some(points_col)).as_bytes());
    let _ = writeln!(
        out,
        "{} item{}",
        items.len(),
        if items.len() == 1 { "" } else { "s" }
    );
}

pub fn render_classwork(out: &mut dyn Write, course: &Course, items: &[ClassworkItem]) {
    if course.section.is_empty() {
        let _ = writeln!(out, "{}", course.name);
    } else {
        let _ = writeln!(out, "{}  ·  {}", course.name, course.section);
    }
    if items.is_empty() {
        let _ = writeln!(out, "nothing posted");
        return;
    }
    let _ = writeln!(out);
    let rows: Vec<Vec<String>> = items
        .iter()
        .map(|it| {
            let raw = if !it.kind.is_empty() {
                it.kind.clone()
            } else {
                it.icon.clone()
            };
            let kind = if raw.is_empty() {
                "—".to_string()
            } else {
                title_case(&raw)
            };
            vec![kind, it.title.clone(), it.dates.clone()]
        })
        .collect();
    let _ = out.write_all(format_table(&["Type", "Item", "Posted / due"], &rows, None).as_bytes());
}

pub fn render_detail(out: &mut dyn Write, a: &Assignment) {
    let _ = writeln!(out, "{}", a.title);
    let _ = writeln!(out, "{}", a.course);
    let _ = writeln!(out);
    if let Some(due) = a.due {
        let _ = writeln!(out, "due     {}", due_text(Some(due), &a.due_text));
    } else if !a.due_text.is_empty() {
        let _ = writeln!(out, "due     {}", a.due_text);
    }
    if !a.points.is_empty() {
        let _ = writeln!(out, "points  {}", a.points);
    }
    if !a.states.is_empty() {
        let _ = writeln!(out, "state   {}", a.states.join(" · "));
    }
    let _ = writeln!(out, "link    {}", a.url());
    if !a.attachments.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "attached");
        for att in &a.attachments {
            let _ = writeln!(out, "  · {}", att);
        }
    }
    if !a.links.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "links");
        for link in &a.links {
            let _ = writeln!(out, "  · {}", link);
        }
    }
}

pub fn render_attachments(
    out: &mut dyn Write,
    course: Option<&Course>,
    att: &Attachment,
    show_text: bool,
) {
    match course {
        Some(c) => {
            let _ = writeln!(out, "{}  ·  {}", att.name, c.name);
        }
        None => {
            let _ = writeln!(out, "{}", att.name);
        }
    }
    if att.files.is_empty() {
        let _ = writeln!(out, "no drive files found");
        return;
    }
    let _ = writeln!(out);
    for f in &att.files {
        let _ = writeln!(out, "  · {:<6} {}", f.kind, f.file_id);
    }
    if !att.error.is_empty() {
        let _ = writeln!(out, "read failed: {}", att.error);
    }
    if show_text && !att.text.is_empty() {
        let _ = writeln!(out);
        let _ = writeln!(out, "{}", att.text);
    }
}

pub fn render_weeks(out: &mut dyn Write, weeks: &[ParsedWeek]) {
    for w in weeks {
        let mut head = if w.title.is_empty() {
            "schedule".to_string()
        } else {
            w.title.clone()
        };
        if let Some(week_of) = w.week_of {
            head.push_str(&format!(
                "  ·  week of {} {}",
                week_of.format("%b"),
                week_of.day()
            ));
        }
        if !w.term.is_empty() {
            head.push_str(&format!("  ·  {}", w.term));
        }
        let _ = writeln!(out, "{}", head);
        if w.assignments.is_empty() {
            let _ = writeln!(out, "  nothing parsed\n");
            continue;
        }
        let mut sorted: Vec<&crate::schedule::ParsedAssignment> = w.assignments.iter().collect();
        sorted.sort_by_key(|a| (a.due.is_none(), a.due));
        let rows: Vec<Vec<String>> = sorted
            .iter()
            .map(|a| {
                let due_col = if a.needs_review {
                    "needs review".to_string()
                } else {
                    due_text(a.due, &a.due_text)
                };
                let day_col = a.day.map(format_listed_day).unwrap_or_default();
                vec![due_col, a.title.clone(), day_col]
            })
            .collect();
        let _ = out.write_all(
            format_table(&["Due", "Assignment", "Listed under"], &rows, None).as_bytes(),
        );
        let flagged = w.assignments.iter().filter(|a| a.needs_review).count();
        if flagged > 0 {
            let _ = writeln!(
                out,
                "{} entr{} need a human look",
                flagged,
                if flagged == 1 { "y" } else { "ies" }
            );
        }
        let _ = writeln!(out);
    }
}

pub fn render_sync(out: &mut dyn Write, course: &Course, result: &Value, applied: bool) {
    let mode = if applied {
        "applied"
    } else {
        "dry run — pass --apply to write"
    };
    let _ = writeln!(out, "{}  ·  {}", course.name, mode);
    let _ = writeln!(out);
    let block = |out: &mut dyn Write, label: &str, key: &str, extra: Option<&str>| {
        let Some(rows) = result.get(key).and_then(Value::as_array) else {
            return;
        };
        if rows.is_empty() {
            return;
        }
        let _ = writeln!(out, "{} ({})", label, rows.len());
        for r in rows {
            let due = r
                .get("due")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("no date");
            let title = r.get("title").and_then(Value::as_str).unwrap_or("");
            let mut line = format!("  · {}  {}", due, title);
            if let Some(extra) = extra {
                if let Some(v) = r.get(extra).and_then(Value::as_str) {
                    if !v.is_empty() {
                        line.push_str(&format!("  ({})", v));
                    }
                }
            }
            let _ = writeln!(out, "{}", line);
        }
        let _ = writeln!(out);
    };
    block(out, "create", "created", None);
    block(out, "update", "updated", Some("was"));
    if let Some(n) = result.get("unchanged").and_then(Value::as_u64) {
        if n > 0 {
            let _ = writeln!(out, "unchanged: {}", n);
            let _ = writeln!(out);
        }
    }
    block(out, "needs review (not written)", "skipped", Some("reason"));
    block(out, "failed", "failed", Some("error"));
    let created_empty = result
        .get("created")
        .and_then(Value::as_array)
        .map(|a| a.is_empty())
        .unwrap_or(true);
    let updated_empty = result
        .get("updated")
        .and_then(Value::as_array)
        .map(|a| a.is_empty())
        .unwrap_or(true);
    let skipped_empty = result
        .get("skipped")
        .and_then(Value::as_array)
        .map(|a| a.is_empty())
        .unwrap_or(true);
    if created_empty && updated_empty && skipped_empty {
        let _ = writeln!(out, "nothing to sync");
    }
}

pub fn render_crosscheck(out: &mut dyn Write, result: &CrossCheck) {
    let _ = writeln!(out, "outstanding work: Skyward vs Classroom");
    let _ = writeln!(out);
    let section =
        |out: &mut dyn Write, label: &str, items: &[&crate::crosscheck::Item], why: &str| {
            let _ = writeln!(out, "{} ({})", label, items.len());
            if !why.is_empty() {
                let _ = writeln!(out, "  {}", why);
            }
            if items.is_empty() {
                let _ = writeln!(out, "  none");
            }
            for i in items {
                let due = i
                    .due
                    .map(format_day_month)
                    .unwrap_or_else(|| "no date".to_string());
                let _ = writeln!(
                    out,
                    "  · {:<12} {} {}",
                    due,
                    truncate_chars(&i.title, 56),
                    truncate_chars(&i.course, 26)
                );
            }
            let _ = writeln!(out);
        };
    let both: Vec<&crate::crosscheck::Item> = result.both.iter().map(|(_, b)| b).collect();
    section(out, "in both (do these first)", &both, "");
    let only_cl: Vec<&crate::crosscheck::Item> = result.only_classroom.iter().collect();
    section(
        out,
        "only in Classroom",
        &only_cl,
        "how these usually look: turned in on paper, or Classroom-only materials",
    );
    let only_sky: Vec<&crate::crosscheck::Item> = result.only_skyward.iter().collect();
    section(
        out,
        "only in Skyward",
        &only_sky,
        "graded in the gradebook but never posted to Classroom",
    );
}

pub fn to_json(value: &Value) -> String {
    serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".to_string())
}

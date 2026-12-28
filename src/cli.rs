use crate::attachments::{self, Attachment};
use crate::backend::Backend;
use crate::crosscheck;
use crate::profile::{self, ClassroomError, SIGNIN_URL};
use crate::render;
use crate::schedule;
use crate::scrape::Course;
use crate::sync_bridge;
use crate::watch;
use clap::{Parser, Subcommand};
use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::process::{Command, Stdio};

#[derive(Parser, Debug)]
#[command(
    name = "classroom",
    about = "Google Classroom assignments, to-do and classwork from the terminal.",
    arg_required_else_help = true
)]
pub struct Cli {
    #[command(subcommand)]
    pub command: Commands,
}

#[derive(Subcommand, Debug)]
pub enum Commands {
    /// Open the classroom Chrome so a human can sign in (once).
    Login {
        #[arg(long, default_value = SIGNIN_URL)]
        url: String,
    },
    /// Show which Google account the classroom profile is using.
    Whoami {
        #[arg(long)]
        json: bool,
    },
    /// List your classes.
    Courses {
        #[arg(long)]
        json: bool,
    },
    /// Work Classroom still has you on (its To-do tab).
    Todo {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        due: bool,
        #[arg(long)]
        detail: bool,
    },
    /// Work marked not turned in.
    Missing {
        #[arg(long)]
        json: bool,
        #[arg(long)]
        detail: bool,
    },
    /// Work you've turned in.
    Done {
        #[arg(long)]
        json: bool,
        #[arg(long, short = 'n', default_value_t = 20)]
        limit: i64,
    },
    /// Materials and posted work for one class.
    Classwork {
        #[arg(long, short = 'c')]
        course: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Full detail for one assignment: points, due date, attachments, state.
    Show {
        #[arg(long, short = 'c')]
        course: Option<String>,
        #[arg(long, short = 't')]
        title: Option<String>,
        #[arg(long, default_value_t = 1)]
        pick: i64,
        #[arg(long)]
        json: bool,
    },
    /// Find the Drive files attached to a classwork item (optionally read them).
    Attachments {
        #[arg(long, short = 'c')]
        course: Option<String>,
        #[arg(long, short = 'm')]
        r#match: Option<String>,
        #[arg(long, short = 'r')]
        read: bool,
        #[arg(long)]
        json: bool,
    },
    /// Print the text of an attachment (for humans and agents).
    Read {
        #[arg(long, short = 'c')]
        course: Option<String>,
        #[arg(long, short = 'm')]
        r#match: Option<String>,
        #[arg(long, short = 'f')]
        file: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Turn a teacher's weekly schedule into structured assignments.
    Parse {
        #[arg(long, short = 'c')]
        course: Option<String>,
        #[arg(long, short = 'm', default_value = "Week")]
        r#match: String,
        #[arg(long, short = 'f')]
        file: Option<String>,
        #[arg(long, short = 'n', default_value_t = 1)]
        weeks: i64,
        #[arg(long)]
        json: bool,
    },
    /// Report (and optionally trigger on) newly posted materials and assignments.
    Watch {
        #[arg(long)]
        once: bool,
        #[arg(long = "loop")]
        loop_: bool,
        #[arg(long, default_value_t = 300.0)]
        interval: f64,
        #[arg(long)]
        baseline: bool,
        #[arg(long, short = 'c')]
        course: Option<String>,
        #[arg(long = "exec")]
        exec_cmd: Option<String>,
        #[arg(long)]
        json: bool,
    },
    /// Read a teacher's weekly schedule and put it into MyStudyLife.
    Sync {
        #[arg(long, short = 'c')]
        course: Option<String>,
        #[arg(long, short = 'm', default_value = "Week")]
        r#match: String,
        #[arg(long, short = 'n', default_value_t = 1)]
        weeks: i64,
        #[arg(long)]
        apply: bool,
        #[arg(long)]
        json: bool,
    },
    /// Compare Classroom's missing work with Skyward's gradebook.
    Crosscheck {
        #[arg(long)]
        json: bool,
    },
    /// Sign out of the classroom profile by deleting it.
    Logout {
        #[arg(long)]
        reset: bool,
    },
}

fn backend_err(err: &mut dyn Write, code: i32, e: ClassroomError) -> i32 {
    let _ = writeln!(err, "{}", e);
    code
}

fn open_or_exit(backend: &mut dyn Backend, err: &mut dyn Write) -> Result<(), i32> {
    backend.open(err)
}

fn require_course(
    backend: &mut dyn Backend,
    course: Option<&str>,
    err: &mut dyn Write,
) -> Result<(Course, Vec<Course>), i32> {
    let all_courses = match backend.courses() {
        Ok(c) => c,
        Err(e) => return Err(backend_err(err, 3, e)),
    };
    let Some(course) = course else {
        let _ = writeln!(err, "--course is required one of:");
        for c in &all_courses {
            let _ = writeln!(err, "  · {}", c.name);
        }
        return Err(1);
    };
    let needle = course.trim().to_lowercase();
    let matches: Vec<Course> = all_courses
        .iter()
        .filter(|c| c.name.to_lowercase().contains(&needle))
        .cloned()
        .collect();
    let Some(target) = matches.first().cloned() else {
        let _ = writeln!(err, "no course matching '{}'", course);
        return Err(1);
    };
    Ok((target, all_courses))
}

fn pick_course_item(
    backend: &mut dyn Backend,
    course: Option<&str>,
    match_: Option<&str>,
    err: &mut dyn Write,
) -> Result<(Course, String), i32> {
    let (target, _) = require_course(backend, course, err)?;
    let Some(hit) = match_ else {
        let items = match backend.classwork(&target) {
            Ok(i) => i,
            Err(e) => return Err(backend_err(err, 3, e)),
        };
        let _ = writeln!(err, "--match is required classwork items:");
        for it in items.iter().take(25) {
            let _ = writeln!(err, "  · {}", it.title);
        }
        return Err(1);
    };
    Ok((target, hit.to_string()))
}

fn is_drive_id(s: &str) -> bool {
    s.chars().count() >= 20
        && s.chars()
            .all(|c| c.is_alphanumeric() || c == '_' || c == '-')
}

fn print_json(out: &mut dyn Write, value: &Value) {
    let _ = writeln!(out, "{}", render::to_json(value));
}

pub fn run_cli(
    cli: Cli,
    backend: &mut dyn Backend,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    match cli.command {
        Commands::Login { url } => cmd_login(&url, out, err),
        Commands::Whoami { json } => cmd_whoami(backend, json, out, err),
        Commands::Courses { json } => cmd_courses(backend, json, out, err),
        Commands::Todo { json, due, detail } => cmd_todo(backend, json, due, detail, out, err),
        Commands::Missing { json, detail } => cmd_missing(backend, json, detail, out, err),
        Commands::Done { json, limit } => cmd_done(backend, json, limit, out, err),
        Commands::Classwork { course, json } => {
            cmd_classwork(backend, course.as_deref(), json, out, err)
        }
        Commands::Show {
            course,
            title,
            pick,
            json,
        } => cmd_show(
            backend,
            course.as_deref(),
            title.as_deref(),
            pick,
            json,
            out,
            err,
        ),
        Commands::Attachments {
            course,
            r#match,
            read,
            json,
        } => cmd_attachments(
            backend,
            course.as_deref(),
            r#match.as_deref(),
            read,
            json,
            out,
            err,
        ),
        Commands::Read {
            course,
            r#match,
            file,
            json,
        } => cmd_read(
            backend,
            course.as_deref(),
            r#match.as_deref(),
            file.as_deref(),
            json,
            out,
            err,
        ),
        Commands::Parse {
            course,
            r#match,
            file,
            weeks,
            json,
        } => cmd_parse(
            backend,
            course.as_deref(),
            &r#match,
            file.as_deref(),
            weeks,
            json,
            out,
            err,
        ),
        Commands::Watch {
            once,
            loop_,
            interval,
            baseline,
            course,
            exec_cmd,
            json,
        } => cmd_watch(
            backend,
            !loop_ && (once || !loop_),
            interval,
            baseline,
            course.as_deref(),
            exec_cmd.as_deref(),
            json,
            out,
            err,
        ),
        Commands::Sync {
            course,
            r#match,
            weeks,
            apply,
            json,
        } => cmd_sync(
            backend,
            course.as_deref(),
            &r#match,
            weeks,
            apply,
            json,
            out,
            err,
        ),
        Commands::Crosscheck { json } => cmd_crosscheck(backend, json, out, err),
        Commands::Logout { reset } => cmd_logout(backend, reset, out, err),
    }
}

fn cmd_login(url: &str, out: &mut dyn Write, err: &mut dyn Write) -> i32 {
    match profile::launch(true, None, url, 8.0) {
        Ok(browser) => {
            let _ = writeln!(out, "Chrome is open on {}", profile::display());
            let _ = writeln!(out, "profile: {}", profile::profile_dir().display());
            let _ = writeln!(
                out,
                "Sign in as the school account only, then run: classroom whoami"
            );
            let pid = browser
                .proc
                .as_ref()
                .map(|p| p.id().to_string())
                .unwrap_or_else(|| "?".to_string());
            let _ = writeln!(out, "leave this running: pid {}", pid);
            0
        }
        Err(e) => {
            let _ = writeln!(err, "{}", e);
            3
        }
    }
}

fn cmd_whoami(
    backend: &mut dyn Backend,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let email = backend.email();
    let allowed = backend.allowed();
    let profile = backend.profile_dir();
    if json_out {
        print_json(
            out,
            &json!({"email": email, "allowed": allowed, "profile": profile}),
        );
        return 0;
    }
    let _ = writeln!(out, "{}", email);
    let _ = writeln!(out, "profile: {}", profile);
    if !allowed.is_empty() {
        let _ = writeln!(out, "pinned to: {}", allowed);
    }
    0
}

fn cmd_courses(
    backend: &mut dyn Backend,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let items = match backend.courses() {
        Ok(c) => c,
        Err(e) => return backend_err(err, 3, e),
    };
    if json_out {
        print_json(out, &json!({"courses": items}));
        return 0;
    }
    render::render_courses(out, &items);
    0
}

fn cmd_todo(
    backend: &mut dyn Backend,
    json_out: bool,
    due: bool,
    detail: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let mut items = match backend.todo() {
        Ok(i) => i,
        Err(e) => return backend_err(err, 3, e),
    };
    if detail {
        for item in items.iter_mut() {
            match backend.detail(item.clone()) {
                Ok(full) => *item = full,
                Err(e) => return backend_err(err, 3, e),
            }
        }
    }
    if json_out {
        print_json(out, &json!({"todo": items}));
        return 0;
    }
    render::render_assignments(out, &items, "to-do", due);
    0
}

fn cmd_missing(
    backend: &mut dyn Backend,
    json_out: bool,
    detail: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let mut items = match backend.missing() {
        Ok(i) => i,
        Err(e) => return backend_err(err, 3, e),
    };
    if detail {
        for item in items.iter_mut() {
            match backend.detail(item.clone()) {
                Ok(full) => *item = full,
                Err(e) => return backend_err(err, 3, e),
            }
        }
    }
    if json_out {
        print_json(out, &json!({"missing": items}));
        return 0;
    }
    render::render_assignments(out, &items, "missing", true);
    0
}

fn cmd_done(
    backend: &mut dyn Backend,
    json_out: bool,
    limit: i64,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let mut items = match backend.done() {
        Ok(i) => i,
        Err(e) => return backend_err(err, 3, e),
    };
    if limit < 0 {
        let keep = (items.len() as i64 + limit).max(0) as usize;
        items.truncate(keep);
    } else {
        items.truncate(limit as usize);
    }
    if json_out {
        print_json(out, &json!({"done": items}));
        return 0;
    }
    render::render_assignments(out, &items, "done", true);
    0
}

fn cmd_classwork(
    backend: &mut dyn Backend,
    course: Option<&str>,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let (target, _) = match require_course(backend, course, err) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let items = match backend.classwork(&target) {
        Ok(i) => i,
        Err(e) => return backend_err(err, 3, e),
    };
    if json_out {
        print_json(out, &json!({"course": target, "items": items}));
        return 0;
    }
    render::render_classwork(out, &target, &items);
    0
}

fn cmd_show(
    backend: &mut dyn Backend,
    course: Option<&str>,
    title: Option<&str>,
    pick: i64,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let mut pool = match backend.todo() {
        Ok(i) => i,
        Err(e) => return backend_err(err, 3, e),
    };
    match backend.missing() {
        Ok(i) => pool.extend(i),
        Err(e) => return backend_err(err, 3, e),
    }
    if let Some(course) = course {
        let needle = course.trim().to_lowercase();
        pool.retain(|a| a.course.to_lowercase().contains(&needle));
    }
    if let Some(title) = title {
        let needle = title.trim().to_lowercase();
        pool.retain(|a| a.title.to_lowercase().contains(&needle));
    }
    if pool.is_empty() {
        let _ = writeln!(err, "no matching assignment");
        return 1;
    }
    if pick < 1 || pick as usize > pool.len() {
        let _ = writeln!(err, "--pick {} is out of range (1..{})", pick, pool.len());
        return 1;
    }
    let item = match backend.detail(pool[(pick - 1) as usize].clone()) {
        Ok(i) => i,
        Err(e) => return backend_err(err, 3, e),
    };
    if json_out {
        print_json(out, &json!({"assignment": item}));
        return 0;
    }
    render::render_detail(out, &item);
    0
}

fn cmd_attachments(
    backend: &mut dyn Backend,
    course: Option<&str>,
    match_: Option<&str>,
    read: bool,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let (target, hit) = match pick_course_item(backend, course, match_, err) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let files = match backend.open_classwork_item(&target, &hit) {
        Ok(f) => f,
        Err(e) => return backend_err(err, 1, e),
    };
    let mut att = Attachment {
        name: hit,
        files,
        text: String::new(),
        error: String::new(),
    };
    if read {
        for f in &att.files {
            match backend.read_drive_file(&f.file_id, &f.kind) {
                Ok((_, text)) => {
                    att.text = text;
                    break;
                }
                Err(e) => att.error = e.to_string(),
            }
        }
    }
    if json_out {
        print_json(out, &json!({"course": target, "attachment": att}));
        return 0;
    }
    render::render_attachments(out, Some(&target), &att, read);
    0
}

fn cmd_read(
    backend: &mut dyn Backend,
    course: Option<&str>,
    match_: Option<&str>,
    file: Option<&str>,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let target: Option<Course>;
    let file_id: String;
    if let Some(path) = file {
        let files = attachments::parse_drive_links(&[path.to_string()]);
        let Some(first) = files.first() else {
            let _ = writeln!(err, "--file must be a Drive URL or a file id");
            return 1;
        };
        target = None;
        file_id = first.file_id.clone();
    } else {
        let (t, hit) = match pick_course_item(backend, course, match_, err) {
            Ok(v) => v,
            Err(code) => return code,
        };
        let files = match backend.open_classwork_item(&t, &hit) {
            Ok(f) => f,
            Err(e) => return backend_err(err, 3, e),
        };
        let Some(first) = files.first() else {
            let _ = writeln!(err, "that item has no Drive file");
            return 1;
        };
        target = Some(t);
        file_id = first.file_id.clone();
    }
    let (title, body) = match backend.read_drive_file(&file_id, "file") {
        Ok(v) => v,
        Err(e) => return backend_err(err, 3, e),
    };
    if json_out {
        print_json(
            out,
            &json!({"course": target, "title": title, "text": body}),
        );
        return 0;
    }
    if !title.is_empty() {
        let _ = writeln!(out, "{}", title);
        let _ = writeln!(out);
    }
    let _ = writeln!(out, "{}", body);
    0
}

#[allow(clippy::too_many_arguments)]
fn cmd_parse(
    backend: &mut dyn Backend,
    course: Option<&str>,
    match_: &str,
    file: Option<&str>,
    weeks: i64,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let local_path = match file {
        Some(p) => !p.starts_with("http") && !is_drive_id(p),
        None => false,
    };
    let texts: Vec<(String, String)>;
    if local_path {
        let p = file.unwrap();
        let content = match fs::read_to_string(p) {
            Ok(c) => c,
            Err(e) => {
                let _ = writeln!(err, "classroom error: {}", e);
                return 1;
            }
        };
        let key = p.rsplit('/').next().unwrap_or(p).to_string();
        texts = vec![(key, content)];
    } else {
        if let Err(code) = open_or_exit(backend, err) {
            return code;
        }
        if let Some(path) = file {
            let files = attachments::parse_drive_links(&[path.to_string()]);
            let Some(first) = files.first() else {
                let _ = writeln!(err, "--file must be a Drive URL or a file id");
                return 1;
            };
            let (title, body) = match backend.read_drive_file(&first.file_id, &first.kind) {
                Ok(v) => v,
                Err(e) => return backend_err(err, 3, e),
            };
            let key = if title.is_empty() {
                first.file_id.clone()
            } else {
                title
            };
            texts = vec![(key, body)];
        } else {
            let (target, hit) = match pick_course_item(backend, course, Some(match_), err) {
                Ok(v) => v,
                Err(code) => return code,
            };
            texts = match backend.schedule_texts(&target, &hit, weeks.max(1) as usize) {
                Ok(t) => t,
                Err(e) => return backend_err(err, 3, e),
            };
        }
    }
    let parsed = schedule::parse_schedules(&texts);
    if json_out {
        print_json(out, &json!({"weeks": parsed}));
        return 0;
    }
    render::render_weeks(out, &parsed);
    0
}

#[allow(clippy::too_many_arguments)]
fn cmd_watch(
    backend: &mut dyn Backend,
    once: bool,
    interval: f64,
    baseline: bool,
    course: Option<&str>,
    exec_cmd: Option<&str>,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    let interval = if interval.is_finite() {
        interval.max(1.0)
    } else {
        300.0
    };
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let mut courses = match backend.courses() {
        Ok(c) => c,
        Err(e) => return backend_err(err, 3, e),
    };
    if let Some(course) = course {
        let needle = course.trim().to_lowercase();
        courses.retain(|c| c.name.to_lowercase().contains(&needle));
        if courses.is_empty() {
            let _ = writeln!(err, "no course matching '{}'", course);
            return 1;
        }
    }
    let handle = |posts: &[watch::Post], out: &mut dyn Write, err: &mut dyn Write| {
        let text = watch::format_new(posts);
        if let Some(cmd) = exec_cmd {
            let child = Command::new("sh")
                .arg("-c")
                .arg(cmd)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .spawn();
            match child {
                Ok(mut child) => {
                    if let Some(mut stdin) = child.stdin.take() {
                        let _ = stdin.write_all(text.as_bytes());
                    }
                    match child.wait_with_output() {
                        Ok(output) => {
                            let stdout = String::from_utf8_lossy(&output.stdout);
                            if !stdout.trim().is_empty() {
                                let _ = writeln!(out, "{}", stdout.trim());
                            }
                            if !output.status.success() {
                                let _ = writeln!(
                                    err,
                                    "trigger exited {}",
                                    output.status.code().unwrap_or(-1)
                                );
                            }
                        }
                        Err(e) => {
                            let _ = writeln!(err, "trigger failed: {}", e);
                        }
                    }
                }
                Err(e) => {
                    let _ = writeln!(err, "trigger failed: {}", e);
                }
            }
        } else if !json_out {
            for p in posts {
                let _ = writeln!(out, "{} · {} · {}", p.kind, p.course, p.title);
            }
        }
    };

    if baseline {
        let posts = backend.scan_posts(&courses);
        let res = match watch::process_posts(posts, courses.len(), true, true) {
            Ok(res) => res,
            Err(e) => {
                let _ = writeln!(err, "classroom error: {}", e);
                return 3;
            }
        };
        let _ = writeln!(
            out,
            "baseline recorded: {} posts across {} courses",
            res.scanned,
            courses.len()
        );
        return 0;
    }
    if once {
        let posts = backend.scan_posts(&courses);
        let res = match watch::process_posts(posts, courses.len(), false, true) {
            Ok(res) => res,
            Err(e) => {
                let _ = writeln!(err, "classroom error: {}", e);
                return 3;
            }
        };
        if json_out {
            print_json(out, &serde_json::to_value(&res).unwrap_or(Value::Null));
            return 0;
        }
        if res.baseline {
            let _ = writeln!(
                out,
                "first run: recorded {} existing posts as a baseline. Run again later to see what's new.",
                res.scanned
            );
            return 0;
        }
        if res.new.is_empty() {
            let _ = writeln!(out, "nothing new ({} posts seen)", res.scanned);
            return 0;
        }
        handle(&res.new, out, err);
        return 0;
    }
    let _ = writeln!(
        out,
        "watching {} courses every {}s",
        courses.len(),
        interval as i64
    );
    let mut first = true;
    loop {
        let posts = backend.scan_posts(&courses);
        let res = match watch::process_posts(posts, courses.len(), first, true) {
            Ok(res) => res,
            Err(e) => {
                let _ = writeln!(err, "classroom error: {}", e);
                return 3;
            }
        };
        first = false;
        if !res.baseline && !res.new.is_empty() {
            handle(&res.new, out, err);
        }
        std::thread::sleep(std::time::Duration::from_secs_f64(interval));
    }
}

#[allow(clippy::too_many_arguments)]
fn cmd_sync(
    backend: &mut dyn Backend,
    course: Option<&str>,
    match_: &str,
    weeks: i64,
    apply: bool,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if !sync_bridge::msl_available() {
        let _ = writeln!(err, "msl isn't available (expected ~/msl)");
        return 3;
    }
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let (target, hit) = match pick_course_item(backend, course, Some(match_), err) {
        Ok(v) => v,
        Err(code) => return code,
    };
    let texts = match backend.schedule_texts(&target, &hit, weeks.max(1) as usize) {
        Ok(t) => t,
        Err(e) => return backend_err(err, 3, e),
    };
    if texts.is_empty() {
        let _ = writeln!(err, "no schedule documents found");
        return 1;
    }
    let _parsed = schedule::parse_schedules(&texts);
    let _ = (apply, json_out, out);
    let _ = writeln!(
        err,
        "msl sync is unavailable in this Rust build (expected ~/msl integration)"
    );
    3
}

fn cmd_crosscheck(
    backend: &mut dyn Backend,
    json_out: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if !sync_bridge::skyward_available() {
        let _ = writeln!(
            err,
            "skyward isn't available: the skyward package isn't importable (expected ~/skyward)"
        );
        return 3;
    }
    if let Err(code) = open_or_exit(backend, err) {
        return code;
    }
    let missing = match backend.missing() {
        Ok(m) => m,
        Err(e) => return backend_err(err, 3, e),
    };
    let skyward_raw = match sync_bridge::skyward_items() {
        Ok(items) => items,
        Err(e) => {
            let _ = writeln!(err, "skyward: {}", e);
            return 3;
        }
    };
    let sky_items: Vec<crosscheck::Item> = skyward_raw
        .iter()
        .map(|v| {
            let mut item = crosscheck::Item::new(
                "skyward",
                v.get("title").and_then(Value::as_str).unwrap_or(""),
                v.get("course").and_then(Value::as_str).unwrap_or(""),
            );
            item.detail = v
                .get("detail")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            item
        })
        .collect();
    let cl_items: Vec<crosscheck::Item> = missing
        .iter()
        .map(|a| {
            let mut item = crosscheck::Item::new("classroom", a.title.clone(), a.course.clone());
            item.due = a.due;
            item.url = a.url();
            item
        })
        .collect();
    let result = crosscheck::cross_check(&sky_items, &cl_items);
    if json_out {
        print_json(out, &result.to_dict());
        return 0;
    }
    render::render_crosscheck(out, &result);
    0
}

fn cmd_logout(
    backend: &mut dyn Backend,
    reset: bool,
    out: &mut dyn Write,
    err: &mut dyn Write,
) -> i32 {
    if !reset {
        let _ = writeln!(
            err,
            "This deletes the Chrome profile, which is the only complete way to\nsign out. Re-run with --reset to do it."
        );
        return 1;
    }
    backend.reset_profile();
    let _ = writeln!(out, "classroom profile deleted");
    0
}

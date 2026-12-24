# ClockifyAnalysis

CLI tool for analyzing Clockify time-tracking data. Generates reports, checks hours against time budgets, and can create default time entries.

## Setup

### Automatic

Simply build the app and let it create a config:

```bash
cargo build --release
clockify create-config   # creates ~/.config/clockify-analysis/ with starter files
```

Then edit `~/.config/clockify-analysis/env` to add your API key, and `~/.config/clockify-analysis/config.toml` to configure your workspace (use `show-projects` to find project IDs after inserting an API key).

### Manual/Local

First, copy `.env.example` to `.env` and add your Clockify API key.
Then copy `config.toml.example` to `config.toml` and fill in your project IDs (use `show-projects` to find them after inserting an API key).
Note that the config in the local directory will take precedence over a global config.


## Shell completion

Completion scripts are in the `completions/` directory.

**Bash** — source it in your `~/.bashrc`, or drop it into `/etc/bash_completion.d/`:
```bash
source completions/clockify.bash
```

**Zsh** — place `completions/_clockify` in a directory on your `$fpath`, then rebuild the completion cache:
```zsh
cp completions/_clockify /usr/local/share/zsh/site-functions/
autoload -Uz compinit && compinit
```

For the description of `create-entry`, both offer the prefixes of tickets booked in the last 30 days (using cached data, see `--cached`).

## Commands

### `create-config`
Creates `~/.config/clockify-analysis/` with a starter `config.toml` and `env` file. Skips any file that already exists with a warning.

```
clockify create-config
```

---

### `show-projects`
Lists all projects in your workspace with their IDs.

```
clockify show-projects
```

---

### `summary`
Shows total hours logged for a month plus an estimate of remaining hours based on remaining workdays.

```
clockify summary [--month <month>] [--year <year>]
```

- `--month` — month name (e.g. `January`, `Sep`, `3`), `cur`/`current` or `last`. Defaults to current month.
- `--year` — defaults to the most recent past occurrence of the given month.

---

### `weekly`
Shows the work hours per day and calendar week (ISO, Monday–Sunday; pauses are not counted). Weekends are only listed if hours were logged. The total shows the logged hours, followed by the total incl. estimation in brackets if it differs. If the week spans two months, the totals are also shown per month.

```
clockify weekly [<week>] [--month <month>] [--year <year>]
```

- `week` — calendar week number, `current` (default) or `last`. Weeks in the future are rejected.
- `--month` — show all weeks that are (partially) in this month instead (month name, number, `cur`/`current` or `last`). Weeks in the future are skipped. A final line shows the month's total (logged, and incl. estimation in brackets, covering the whole month).
- `--year` — year of the week number (default: current) or of the month (default: most recent past occurrence).

Estimate: upcoming workdays (excluding time off and public holidays) count as 8h. If today or yesterday has less than 3h logged, it is counted as 8h as well and a warning is printed. Days whose time differs from the logged time are marked `(estimated)`.

---

### `lint`
Checks time entries for common issues: missing pause, overlapping entries, entries without descriptions, days with no time tracked, and time logged on non-workdays or time-off days.

Exits with code 2 if violations are found.

```
clockify lint [--month <month>] [--year <year>]
```

---

### `create-report`
Downloads a PDF report for a given month from Clockify.

```
clockify create-report [--month <month>] [--year <year>] [--output <path>]
```

- `--month` — defaults to last month.
- `--output` — output file path. Defaults to `Report MM-YYYY.pdf`.

---

### `create-default-entries`
Creates the default time entries defined in `config.toml` for a given day, starting at the specified time. Checks for conflicts with existing entries before creating anything.

```
clockify create-default-entries [--day <day>] [--start <time>]
```

- `--day` — `today` (default), `yesterday`, `tomorrow`, a weekday name (`monday`, `fri`, …), or `D.M.` (e.g. `24.12.`). Weekday names and `D.M.` always resolve to the most recent past occurrence.
- `--start` — start time in `h:mm` or `hh:mm` format. Defaults to `9:00`.

---

### `create-entry`
Creates a single work entry or break for a given day.

```
clockify create-entry [--day <day>] [--time <length>] [--start <time>] [--insert] [--break] [--force] [description...]
```

- `--day` — same format as for `create-default-entries`. Defaults to `today`.
- `--time` — length as `Xh` or `Xm` (e.g. `2h`, `30m`). Defaults to `2h`, or `30m` for breaks.
- `--start` — start time in `h:mm`/`hh:mm`, or `next` (default) to append to the day's last entry. `next` fails if the day has no entries yet. With `--insert`, an explicit start time is required.
- `--insert` — insert at `--start`, moving conflicting and following entries back-to-back while preserving their durations. An entry containing the insertion start is split into `(1/2)` and `(2/2)` parts. If nothing conflicts, a warning is printed and the entry is still created.
- `--break` — create a break (in the pause project, non-billable).
- `--force` — ignore the restrictions below (they are printed as warnings instead).
- `description` — required for work entries, must be empty for breaks. Several words are joined with spaces, so quoting is optional. Shell completion offers the prefixes `ABC-123 (short description)` of tickets booked in the last 30 days (see [Shell completion](#shell-completion)).

Restrictions: the day must be a workday (Mon–Fri), the length must be a multiple of 30 minutes and at most 2 hours, the entry must lie between 6:00 and 21:00, and without `--insert` it must not overlap an existing entry.

---

### `show-entries`
Lists all entries of a day with their times and lengths, marking breaks and gaps, followed by the work and pause totals (the same listing `create-entry` prints after creating an entry).

```
clockify show-entries [--day <day>]
```

- `--day` — same format as for `create-default-entries`. Defaults to `today`.

---

### `list-tickets`
Lists the tickets booked recently, most recent first, as `ABC-123 (short description)` followed by the days since their last entry. Tickets are read from entry descriptions of the form `ABC-123 (short description) task description` (3–4 letters, a dash, 1–5 digits; the short description is optional).

```
clockify list-tickets [--days <days>]
```

- `--days` — number of days to look back (today is always included). Defaults to `14`.

---

### `time-budget`
Reports time budget planning and constraints. Budgets are defined in `config.toml` as `[[time-budget]]` entries.

```
clockify time-budget [--id <id>] [--list]
```

- `--list` — lists all configured budgets in descending chronological order with numeric IDs.
- `--id` — which budget to inspect: `current` (default, the one containing today, or the most recent), `prev`/`previous`, `next` (nearest budget starting in the future), or a numeric ID from `--list`.

The report shows logged hours, remaining planned workdays (broken down by days off and public holidays), time-off days, and overflow (hours under or over budget).

### `mirror-kimai`
Mirrors a month's work-project entries from Clockify to Kimai v2. Clockify is authoritative: Kimai timesheets of the configured user and project in that month are compared by begin, end, description and activity. Identical ones are kept, all others are deleted, and missing ones are created.

```
clockify mirror-kimai [--month <month>] [--year <year>] [--dry-run]
```

- `--month` — defaults to last month.
- `--dry-run` — only print the planned changes (`-` delete, `+` create).

Requires a `[kimai]` section in `config.toml` and `KIMAI_API_TOKEN` in the env file. Notes:
- Times are rounded to the nearest minute.
- If an exported (locked) Kimai timesheet would have to be deleted, nothing is changed.
- Kimai interprets times in its user's timezone, which must match `timezone` in `config.toml`. Each created timesheet is verified; on a mismatch (wrong timezone or Kimai rounding rules) it is removed again and the run stops.
- Running Clockify entries are skipped.
- Use `--no-cache` to make sure the latest Clockify data is mirrored.

---

## Configuration

See `config.toml.example` for all available options.

## Caching & rate limits

Clockify's Free plan allows only 30 API requests per hour, so API responses are cached in `$XDG_CACHE_HOME/clockify-analysis/` (default `~/.cache/clockify-analysis/`), separately per API key (keyed by a hash, the key itself is not stored):

| Data                               | Cached for |
|------------------------------------|------------|
| User (ID, default workspace)       | 1 week     |
| Time entries older than 14 days (frozen) | 1 day |
| Time entries 2–14 days old         | 15 minutes |
| Time entries of the last 2 days    | never      |

Time entries are cached per UTC month and tracked per day, shared by all commands regardless of their range or project. If only the last 2 days are missing, just those are fetched; otherwise the newest 1000 entries are fetched in one request, which usually refreshes everything of interest at once. With `--verbose`, each command prints to stderr whether data came from the cache or the API. Creating an entry marks its day as stale.

Pass `--no-cache` to any command to ignore the cache (fresh results are still stored). Pass `--cached` to use cached data regardless of its age instead; only days never fetched before are requested from the API. On hitting the rate limit, the app retries briefly, or stops with Clockify's message if the hourly limit is reached.

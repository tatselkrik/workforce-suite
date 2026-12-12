# Saved queue filters

Workforce HR offers personal presets in Daily attendance, Leave requests,
Onboarding task follow-ups and Employee services. Expand **Saved filters** in the
queue. Name the current filters and choose **Save as new filter**. Select a preset
and **Apply filter** to restore it. **Update selected filter** replaces its name
and settings; **Remove filter** asks you to confirm removal of that preset only.

Attendance presets can follow the company’s current day, yesterday, or the
selected date. Leave presets can use saved optional dates, Last 7 days, Last 30 days
or This month. Relative dates are resolved using the current company date when
applied. Open, overdue and due-today task/request filters remain relative.
**No department** is distinct from **All departments**.

Applying a preset clears a single-record employee focus and restarts queue
pagination. It does not change employee, attendance, leave or service records.
Existing own/team/assignment checks and approval eligibility still determine the
visible results. Hidden workspaces remain hidden. Preferences grant no permission.

## Persistence contract

Each protected staff account has at most 20 presets per company, named distinctly
within each queue. Names/searches and payload sizes are bounded. Storage is a
private RLS table with no direct client privileges. Public invoker wrappers call
private helpers that bind the actor from the authenticated session and check
current desktop membership. No Auth metadata supplies authorization or presets.
Queries use current access before and after the protected response. Company/user,
schema, revision, request identity and exact submitted values must match before
a save is acknowledged. Load occurs on first use or explicit reload, without
periodic polling. Fictional source-build sessions retain presets in memory only.

Concurrent changes use optimistic revisions. An uncertain save retains its exact
request and supports **Retry same change** or **Reload saved filters**. An exact
retry confirms the same revision. Reusing an identity with different values or
overwriting a newer version is rejected. After loading a conflicting newer
version, **Keep loaded version** closes the uncertain change without overwriting
it. Preset changes do not alter report views, roles, payroll or immutable history.

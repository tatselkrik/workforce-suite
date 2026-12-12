# Workforce HR search

Select **Search** in the header or press **Ctrl+K**. Search uses the current loaded
snapshot. Refresh normally to include newly saved records; typing does not poll
the database or change a record.

| Result | Searchable fields | Current boundary |
| --- | --- | --- |
| Employee | Name, employee code, job title | Existing personnel or own/team directory scope |
| Applicant | Name, applied-for position | Recruiting responsibility, current company and enabled Hiring workspace |
| Page | Page title and common workflow terms | Current desktop page permissions and optional workspace visibility |
| Action | Add employee, Add applicant | Current creation authority; opens a draft only |

An empty query suggests pages and actions. Results show their type, and lists show
up to 40 matches. Exact titles sort before broader matches. Refine the query to
narrow a long list. Press **Enter** to open a sole match, or **Escape** to close.
Private contact fields and confidential case text are not part of this search.

Search is unavailable while an edit, pending save or protected confirmation is
open. Its disabled tooltip names the current prerequisite. Employee and applicant
records opened from search provide **Back to search results**. For edited applicant
details, this asks before discarding; **Keep editing** retains the draft, and a
confirmed **Discard changes** returns to the same query. Finish any nested
interview, file, offer or onboarding draft first. A pending application save blocks
closing and discard. An account,
role, team or optional-workspace change clears the old query and rechecks scope.
Selection is authorized again against the current snapshot; a stale result does
not create authority to open a missing or restricted record.

The separate Payroll desktop keeps its existing navigation. This search does not
add payroll administration or expose another employee's payslip.

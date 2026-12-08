# Session management

zvtimer used to read and write only `session1` of the solves file. This adds
sessions to the TUI: switch between them, start a new one, merge two, split
one, rename and delete.

## Behaviour

### Main screen

- `s` opens the session picker. The Solves panel title shows the current
  session's name.
- `p` splits the session at the selected solve. A name prompt appears in the
  footer; enter splits and esc cancels. The selected solve and everything
  newer move to a new session, which sits right after the original in the
  list and becomes the current session.
- Splitting at the oldest solve is refused, because it would leave the
  original empty.

### Session picker

An overlay listing each session's name, solve count and the date of its last
solve.

| Key               | Action                                                     |
| ----------------- | ---------------------------------------------------------- |
| `↑` `↓` / `k` `j` | Move the highlight                                         |
| `enter`           | Switch to the highlighted session and close the picker     |
| `n`               | New session: name prompt, created empty at the bottom of the list, becomes current |
| `m`               | Merge the highlighted session into the current one (y/n)   |
| `r`               | Rename the highlighted session                             |
| `x`               | Delete the highlighted session and its solves (y/n)        |
| `esc` / `s` / `q` | Close                                                      |

### Details

- **Merge order.** The two sessions are interleaved by solve time, each
  keeping its own internal order, so ao5 and ao12 follow the order the solves
  were done in. The current session keeps its name and the other is removed.
- **Name prompts.** New and split prompts start empty with today's date as
  the default, so enter alone accepts it. Rename starts with the existing
  name.
- **Last session.** The only remaining session can't be deleted.
- **Deleting the current session** switches to its neighbour first.
- **Reopening.** The app starts in the session it was last in.
- **Space** doesn't arm the timer while the picker or a prompt is open.

## File format

The file stays a csTimer export. What csTimer expects, from its source:

- **`sessionN`** is the highest session id. csTimer reads sessions 1 to
  `sessionN` and drops anything above it, so creating or deleting a session
  sets it to the highest id. It is 15 when absent.
- **Ids stay contiguous.** Deleting or merging away a session moves the
  highest-numbered session into the gap, as csTimer does. A gap would
  otherwise show up in csTimer as an empty session.
- **`rank`** in a session's `sessionData` entry is its place in the list,
  renumbered from 1 after every structural change. A new session goes last; a
  split-off session goes right after its source.
- **`properties.session`** is the current session.
- **`opt`**, csTimer's per-session settings, is copied from the current
  session to a new one.
- **Names** are stored HTML-escaped, so they are unescaped on read and
  escaped on write. A name can also be a JSON number.

The sessions in a file are those with a `sessionK` array, plus those with a
`sessionData` entry no higher than `sessionN`.

Sessions that aren't modified keep their JSON exactly as it was. Solves that
pass through zvtimer (the current session, and a session merged into it) lose
csTimer's extra per-solve data such as multi-phase splits.

## Code

| Module       | Change                                                        |
| ------------ | ------------------------------------------------------------- |
| `storage.rs` | `SolveFile` knows about sessions: list, load, create, rename, delete, split, current. Operations change the document in memory and are followed by a single atomic write, so a merge or split is never half-saved. |
| `solve.rs`   | `merge_by_time`, a pure interleave of two solve lists.        |
| `app.rs`     | `confirming_delete` becomes `prompt` (delete solve, delete session, merge, name entry), plus the picker's highlight and a cached session list. |
| `ui.rs`      | The picker overlay, the session name in the Solves title and a footer line per prompt. |

`chrono` is added for the local date in default names and the picker's date
column.

## Errors

- A session containing a malformed solve can't be switched to or merged. The
  footer says why and nothing changes.
- A failed write behaves as before: the footer shows "Not saved", the
  in-memory state is kept, and the next successful save writes everything.

## Testing

- **Storage:** each operation against the csTimer export fixture, checking
  ids, `sessionN`, ranks, the current session and that untouched sessions
  survive.
- **App:** key-driven tests for every flow through the existing harness.
- **UI:** render tests for the overlay and each prompt.

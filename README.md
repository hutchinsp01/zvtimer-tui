# zvtimer

A Rubik's cube timer for the terminal. It shows a WCA-style 3x3x3 scramble,
times the solve, and records it to a file in csTimer's export format. Solves
are kept in sessions, which can be started, merged and split.

## Running

```bash
cargo run --release
```

Solves are saved to `zvtimer/solves.txt` in your user data directory
(`~/Library/Application Support` on macOS). To use a different file, pass its
path:

```bash
cargo run --release -- ~/cubing/solves.txt
```

The file is created if it doesn't exist. `--hold-ms` changes how long space
has to be held before the timer is armed (300 ms by default).

## Keys

| Key                   | Action                                          |
| --------------------- | ----------------------------------------------- |
| `space` (hold)        | Arm the timer. Release once it turns green to start. |
| any key               | Stop the timer                                  |
| `↑` `↓` / `k` `j`     | Select a solve                                  |
| `2`                   | Toggle +2 on the selected solve                 |
| `d`                   | Toggle DNF on the selected solve                |
| `x`                   | Delete the selected solve (asks first)          |
| `n`                   | Skip to another scramble                        |
| `p`                   | Split the session at the selected solve         |
| `s`                   | Open the session picker                         |
| `t`                   | Choose what scrambles are of                    |
| `b`                   | Connect a smart cube, or let go of it           |
| `q` / `ctrl-c`        | Quit                                            |

## Sessions

Each session has its own solves and statistics. The name of the current one
is shown above the solve list, and the timer reopens in the session it was
last in.

`s` opens the session picker, which lists every session with its number of
solves and the date of its last one:

| Key                   | Action                                          |
| --------------------- | ----------------------------------------------- |
| `↑` `↓` / `k` `j`     | Highlight a session                             |
| `enter`               | Switch to the highlighted session               |
| `n`                   | Start a new session and switch to it            |
| `m`                   | Merge the highlighted session into the current one (asks first) |
| `r`                   | Rename the highlighted session                  |
| `x`                   | Delete the highlighted session and its solves (asks first) |
| `esc` / `s` / `q`     | Close the picker                                |

A new session is named after today's date unless you type something else.

Merging moves the highlighted session's solves into the current session and
removes the emptied one. The two sets of solves are interleaved by the time
they were done, so the averages follow the order you solved in.

To split a session, select a solve and press `p` on the main screen. That
solve and every newer one move to a new session, listed straight after the
original, and the timer carries on in the new one. This is the way out of
having forgotten to start a new session some solves ago.

## Scramble types

`t` opens the scramble menu, which has a tab for each type of scramble:
`3x3x3`, the whole cube, `OLL` and `PLL`. `←` `→` (or `h` `l`, or `tab`) move
between the tabs, `enter` uses the type whose tab is open, and `esc` closes
the menu leaving things as they were.

What is chosen belongs to the session, and is saved with it in the solves
file: each session remembers its type and its OLL and PLL cases, and switching
session switches scrambles. A new session starts with the choice of the one
it was made from.

### OLL

The OLL tab lists the 57 OLL cases, with a picture of the highlighted one and
an algorithm that solves it. With cases chosen, scrambles leave the first two
layers solved and the last layer in one of them, picked at random each time,
turned any way round and with its pieces permuted at random. With none
chosen, every case comes up.

The scramble is found by the same solver as a full one, so it is nothing like
an algorithm for the case done backwards and doesn't give away how to solve
it. It is the shortest of the scrambles to several such states: typically 15
to 17 moves, where a full scramble is about 20. Never fewer than 14, since a
scramble much shorter than that starts to be an algorithm.

Where the last layer's pieces are makes no difference to which case a
scramble gives, so the cube doesn't have to be solved before the next one: it
is enough to have finished the OLL.

### PLL

The PLL tab lists the 21 PLL cases in the same way, by their letters. Its
picture of a case shows the colours of the stickers round the sides of the
top layer, held with yellow on top and green at the front.

Scrambles leave the cube solved but for the last layer's pieces being in the
places of one of the cases chosen, with the top layer turned any way before
and after. That only allows sixteen states for a case, and the solver always
gives the same scramble to a state, so each scramble starts with two turns
picked at random and the solver finds the rest. It comes to about 18 moves:
never fewer than 14, and at most 23.

A turn of the top layer before the scramble doesn't change the case, so the
top layer needn't be lined up after a solve.

### Practising cases

| Key                   | Action                                          |
| --------------------- | ----------------------------------------------- |
| `↑` `↓` / `k` `j`     | Highlight a case                                |
| `1`–`57`              | Jump to the OLL case with that number           |
| `space`               | Choose the highlighted case, or stop choosing it |
| `a` / `c`             | Choose every case / none                        |
| `e`                   | Type your own algorithm for the highlighted case |
| `?`                   | Mark the highlighted case as being learnt, or stop |

Beside each case are how many solves of it there are in the session, the
best of them, the mean of them all, and under `last12` the mean of the latest
12, which shows how the case is going now. Under the clock there is also
`mem`, the chance you would remember the case if it came up now.

The same stats, and the number of DNFs, are shown under the clock on the main
screen while there is anything to show: for the cases the session's scrambles
are for, and any others of that set it has solves of. Many cases are put in
columns, as many as fit.

A solve of a case is recorded with the case in its comment, as `OLL 27` or
`PLL T`, and the solve list gains a column for it. The case is worked out
from the scramble, so the same goes for a scramble to a case that came from
elsewhere, and a solve without the comment still counts towards its case.

Both means leave DNFs out, which have a column of their own.

The cases you are slower at come up more often, going by the latest 12 solves
of each. For this a DNF does count, as the slowest time any case has had, so
a case that keeps going wrong comes up more as well. A case's chance goes
with the square of how that figure compares with the fastest chosen case's: half as slow again
comes up a little over twice as often, and three times as slow or worse nine
times as often. A case with no solves yet is treated as the slowest.

The cases you are likelier to have forgotten come up more often as well. Each
case has a memory, kept the way Anki schedules its cards (FSRS) but counted in
solves of the set rather than days: a case solved cleanly is taken to be
remembered for about 15 more solves, and each time it is remembered after a
gap that stretches, by more the nearer it was to forgotten. Solving it again
straight away adds little. A DNF, or a solve twice as slow as the case
usually is, cuts the memory back so the case returns within 20 solves; one
that is 1.3 times as slow counts as remembered, but only just. A day without
solving counts as 30 solves, so after a break the cases longest unseen come
first. A case that is well remembered keeps as little as a sixteenth of the
weight its times give it, and one with no solves yet keeps it all. The
numbers behind this are constants at the top of the memory model in
`cases.rs`.

Solves go to the current session whatever they were of, so keep a session
for a case set to keep its times apart.

### Your own algorithms, and cases being learnt

Each case is shown with an algorithm that solves it. Press `e` on a case to
type the one you use instead: brackets, wide turns (`r` or `Rw`), slices and
rotations are all understood. It is only kept if it solves the case, from
any side, so a slip in typing it is caught. Enter with nothing typed goes
back to the algorithm the case came with.

Press `?` on a case you are still learning. Whenever a scramble is of a case
marked that way, its algorithm is shown under the clock once the timer has
started. Nothing is shown before then, so recognising the case is still up
to you, and cases that aren't marked show nothing at all.

Both are yours rather than a session's: they are saved in the solves file as
soon as they are changed, whether or not the menu is then cancelled, and
apply in every session.

## Smart cube

`b` looks for a GAN smart cube over Bluetooth and follows it: the GAN 16 UI,
and the others that speak the same protocol (14 UI, 12 UI Maglev). Turn a
face to wake the cube first, and close anything else that is connected to
it, since it only talks to one thing at a time. How that is going, and then
the cube's name and battery, are shown under the scramble. `b` again lets go
of the cube.

The first time, macOS asks whether your terminal may use Bluetooth. It has
to be allowed, in System Settings under Privacy & Security if it was once
refused.

### Cases

With a cube connected and scrambles of OLL or PLL cases, there is nothing to
scramble. Hold space and release it, as to start any solve: a case comes up
under the clock, drawn large and turned the way it is to be solved, and the
clock starts at that moment, so that telling which case it is counts. You do
its algorithm on the cube as the cube is, and the clock stops by itself at
the turn that would have solved the case. A second and a half later the next
case comes up and the clock starts again, and so on with nothing pressed,
until a key is.

That works because the cube reports every turn: what your turns would have
done to the case drawn can be worked out without the cube ever being in it.
So the cube is never solved between cases, and needn't be. Its last layer
ends up in a mess, which makes no difference. The cube can be held any way
up, and turning the top layer first, or the whole cube, is fine.

The picture follows the cube, each turn moving its stickers as it would the
case's. For that the cube is taken to be held with yellow on top and green
in front, until a case is solved holding it another way, which shows how it
is held. Turned over part of the way through the cases, the picture is wrong
until the next case is solved. The judging doesn't depend on it.

- **Solved**: the clock stops and the time is recorded, as soon as the last
  layer would be oriented (OLL) or the cube solved but for a turn of the top
  (PLL).
- **Wrong algorithm**: if an algorithm is finished, leaving the first two
  layers solved again, but the case isn't solved and the cube is then left
  alone for two seconds, the solve is recorded as a DNF with the time of its
  last turn, and the next case comes up. A pause before starting, or part of
  the way through, is not taken for that.
- **Giving up**: any key stops the clock, records a DNF and stops cases
  coming up. `d` takes the DNF off again if the judging was wrong.
- **Thrown away**: `esc` stops the clock and records nothing, and stops
  cases coming up. The same case is still to do. So is one that has been up
  for twenty seconds without the cube being turned.

Any key between cases stops the next one coming up, and space starts them
again. The next case waits while the cube's first two layers aren't solved,
so there is time to put them back after an algorithm went astray.

Everything else is as without a cube: which cases come up and how often,
their stats, and the algorithm shown for a case being learnt.

### Recognition

A case's time runs from when it comes up, so it has two parts: telling which
case it is, and doing its algorithm. The cube's first turn divides them. The
time up to it is the case's recognition time, and is kept with the solve.
Turning the top layer to line the case up counts as having recognised it.

Between cases, the line under the clock says how the last solve divided,
and the mean of each part over the session's solves that have them:

    recognition 0.85 · execution 2.41
    mean of 17: recognition 1.12 · execution 2.58

The panel of cases gains a `reco` column: each case's mean recognition time
over its latest 12 solves that have one, DNFs left out. Solves done at the
keyboard have no recognition time, and nothing about them changes.

The times are in the solves file under the property
`zvtimerRecognitionTimes`, each under when its solve was done, which csTimer
ignores.

### The whole cube

With scrambles of the whole cube, the scramble is done on the cube as usual.
The clock turns green once the cube is in the scrambled state, starts at the
next turn, and stops when the cube is solved. Any key before that stops it
as a DNF. The solve is timed in [stages](#stages) along the way.

The scramble is followed as you do it, starting from a solved cube: each
turn made is greyed out, and a half turn that is half done is yellow. If the
cube leaves the scramble, with a wrong turn or one too many, the scramble is
struck through in red until the turn is undone. The cube can be held any way
up for it.

### If the cube has lost track

A smart cube works out where its pieces are from the turns it has felt, and
can come to be wrong, after which nothing here will agree with what is in
your hands. Solve the cube and press `z` to say that it is solved now. That
lasts until the cube is next connected; resetting it in GAN's own app is the
lasting fix.

Times are taken from when each turn's message arrives, which over Bluetooth
is a few hundredths of a second after the turn.

## Stages

A whole solve done on a smart cube is timed in four stages as well: cross,
F2L, OLL and PLL. Nothing is pressed. Each stage ends at the turn that first
leaves it done, the cross on whichever face it is made on, and one that is
skipped takes no time. The stages done so far are shown under the running
clock, and between solves the stages of the newest solve are under its time,
above the mean of each stage over the session.

The four pairs of F2L are timed too, in the order they are done. A pair is
done at the turn that first leaves that many pairs in their places beside the
cross, so the first pair's time runs from the end of the cross and includes
finding it. While F2L is being done, the line under the clock counts them
off, as in `F2L 2/4…`, and between solves there are two more lines:

    pairs 5.21 · 8.40 · 6.02 · 7.15
    mean of 12: pairs 6.10 · 7.80 · 6.90 · 6.40

A pair taken out again to put another in doesn't undo its time. Two pairs
that go in on the same turn give the second a time of nothing.

Solves timed from the keyboard, solves of a case and solves given up on have
no stages.

### F2L cases

Where a pair's corner and edge are when the pair is begun is its case, of
which there are 41, and the cube says where every piece is. So the case
behind each pair is recorded with how the pair went, and a session with such
solves has a panel of F2L cases under the clock, the slowest first:

     #   n   mean   look turns short  a short way               case
    29   3   9.84   4.10  13.3     7  U2 R U' R' F' U' F        corner in, white front · edge front, R up
    24   5   8.02   3.55  11.0    12  U2 F2 U2 F U F' U F2      white up · edge right, R up
     4   7   3.10   1.20   3.4     3  R U R'                    white right · edge back, F up

- `#` is the case's number, 1 to 41, as [SpeedCubeDB](https://speedcubedb.com/a/3x3/F2L)
  and most lists of the cases have them, which is where to look for other
  ways of doing it.
- `n` is how often the case has come up, and `mean` the mean time it took,
  from the pair before it going in.
- `look` is how much of that went by before the pair's first turn: the time
  spent finding the pair and deciding what to do. Turning the whole cube
  round is part of it, since the cube reports only turns of its faces.
- `turns` is the mean number of quarter turns the pair took, a half turn
  being two.
- `short` is how many quarter turns *a short way* of doing the case takes:
  the fewest turns of the top, right and front that do it, with the slot at
  the front right and the top turned to where the case is told from. Lining
  the top up is a turn or two more. A case whose `turns` are far above its
  `short` is one being done the long way round. The short way isn't always
  the most comfortable one, only one that shows how few turns the case
  needs.

A case is named as it looks with the cross on the bottom and the pair's slot
at the front right, whichever slot it is, and whatever colours you use.
*White* is the cross's colour, and `F` and `R` are the colours of the slot's
front and right, so `F up` is an edge with its front colour on top. First
comes where the corner is: on top, by which way its white sticker faces, or
`corner in`, in its slot. Then the edge: on top, by where it is once the
corner is over the slot (or, with the corner in, once the edge is at the
front), or `edge in`. A turn of the top doesn't change the case.

*A piece in another slot* is not one of the 41, and has no number: one of the
pair's pieces was in a different pair's slot, and had to be taken out first.

On a narrow screen what the cases are called is cut short, and the numbers
are what there is to go by.

The pairs are in the file's `zvtimerF2lPairs` property, each solve's under
its unix time, as a list of `[case, ms, look ms, turns]`.

Stage times aren't part of a solve. They are all in the file's
`zvtimerStageTimes` property, each under the solve's unix time, and the pair
times likewise in `zvtimerPairTimes`. Deleting a
solve leaves its stage times behind, where nothing reads them.

## Solves file

The file is the same single-line JSON that csTimer's "Export to file"
produces, so it can be imported into csTimer, and a csTimer export can be
opened directly:

```json
{"session1":[[[0,12340],"R U R' U' ...","",1795412361]],"properties":{...}}
```

Each solve is `[[penalty, milliseconds], scramble, comment, unix time]`, where
the penalty is `0`, `2000` for a +2 or `-1` for a DNF.

Sessions are csTimer's own: `session1`, `session2` and so on, with their
names and order in `properties.sessionData` and the current one in
`properties.session`. They are kept the way csTimer keeps them, so its session
manager shows the same list. A session you don't change is written back
exactly as it was, as are csTimer's settings. Extra data csTimer attaches to
a solve, such as multi-phase splits, is lost from a session once zvtimer
rewrites it: by adding to it, editing it, merging into it or splitting it.

## Holding space

Terminals that implement the kitty keyboard protocol (kitty, Ghostty, WezTerm
and others) report key releases, so the timer starts at the exact moment space
comes up.

Other terminals only report presses. There the hold is recognised from the
keyboard's auto-repeat, and the release from the repeats stopping. The start
is backdated to when they stopped, so it is accurate to within about half a
repeat interval, typically 15–45 ms.

## Code layout

| Module        | Responsibility                                               |
| ------------- | ------------------------------------------------------------ |
| `solve.rs`    | `Solve`, `Penalty`, `Outcome`, merging by time, formatting   |
| `stats.rs`    | Best, mean and rolling WCA averages                          |
| `timer.rs`    | The timer state machine: idle, holding, ready, running       |
| `input.rs`    | Turns raw key events into "held" and "released"              |
| `scramble.rs` | The `Scrambler` trait, the 3x3x3 scrambler, background queue |
| `algs.rs`     | Your own algorithms, and the cases being learnt              |
| `oll.rs`      | The OLL cases: algorithms, setup moves and pictures          |
| `pll.rs`      | The PLL cases, likewise                                      |
| `cases.rs`    | Both sets of cases: tags, stats, memories and weights       |
| `storage.rs`  | The csTimer-format file and the sessions in it               |
| `stages.rs`   | The four stages of a solve, told from a smart cube           |
| `recognition.rs` | How long a smart cube's cases took to recognise           |
| `f2l.rs`      | The cases of F2L, told from a smart cube                     |
| `app.rs`      | Application state, key handling, prompts and the picker      |
| `ui.rs`       | Drawing                                                      |
| `terminal.rs` | Terminal setup and teardown                                  |

Time is always passed into `app`, `timer` and `input` rather than read from
the clock, so their behaviour is tested without sleeping. To add another
puzzle, implement `Scrambler` and hand it to `ScrambleQueue::spawn`.

```bash
cargo test
```

# Linux GUI harness

Runs the app from the `.deb` on a Linux x64 test machine with no screen
(Xvfb and openbox) through a list of cases, and writes what happened to
`result.json`. Every case is a data file; deciding whether a case passed
uses only text: the app log, the windows it opens (`xdotool`) and the bytes
on disk. A screenshot is taken only when a case fails, or always with
`--screenshots`.

The harness runs on the test machine itself. Copy this folder there (for
example with `scp -r`) and run it over SSH; it holds no host names or
credentials.

Needs: `xvfb`, `openbox`, `xdotool`, `wmctrl`, `x11-utils`, `imagemagick`
(screenshots), `unzip`, `python3` (input generators and the inspector
client), `dbus-run-session`, `pdftotext` and `pdffonts` from `poppler-utils`
and `mutool` from `mupdf-tools` (the `pdf-text` and `pdf-structure` checks),
what `validators/install.sh` installs for the `validate` key and the
`xlsx-model` check (see [Validators](#validators-linux)),
and `sudo -n apt-get` when it has to install a package. The cases that ask
the page for its state also need `ci/eo-inspect.py` of this repository, two
folders above this one; `HARNESS_INSPECT` names it when the folder was
copied without it. The cases with the fake desktop portal need
`dbus-daemon` and `python3-gi`; its self-test also opens a GTK file chooser
(`gir1.2-gtk-3.0`).

## Use

```
./backup.sh ~/harness-backup          # recovery data, recent files, window state
./status.sh some.deb other.deb        # installed version and binary sha256
./run.sh all --deb some.deb           # all cases, installing some.deb if needed
./run.sh txt-emoji --control          # one case, judged by its control_expect
./restore.sh ~/harness-backup         # put the user state back, checked by sha256
./selftest.sh                         # the probes and the PDF checks, without the app
./upgrade.sh --to new.deb --reset-state   # an earlier release, then new.deb over it
```

`run.sh CASE|all [--deb FILE] [--previous FILE] [--control] [--screenshots] [--keep-display] [--out DIR]`.
`CASE` is one case, or several in one argument, separated by spaces. It
refuses to start while the app is running or while the recovery folder has
entries, so a recovery prompt never gets in the way. Without `--deb` the app
must be installed already; when it is not, run.sh exits 2. `--previous` is
the `.deb` of an earlier version: it is unpacked under `--out`, not
installed, for the cases that run two versions at once (`first_app`,
`second_app`); without it those cases are skipped. Results go to `--out`,
by default `$HARNESS_WORK/run-<date>` (`HARNESS_WORK` defaults to
`~/eol-harness-work`); each case has its folder there with the generated input
(`source/`), the copy the app opened and the app log. The display is
`$HARNESS_DISPLAY`, `:99` by default; when run.sh started Xvfb or openbox, it stops them on exit unless `--keep-display` is given. Exit status: 0 every case ok, 1 some
case failed, 2 the harness could not run.

The binary has no commit id in it, so `status.sh` tells builds apart by the
sha256 of `/usr/bin/euro-office-lite`, compared with the one inside each
`.deb` it is given. A Dev Build and a release can share a version string.

## Running in CI

`.github/workflows/harness-linux.yml` ("Harness (Linux)") runs `run.sh all`
against the `.deb` of a "Linux Dev Build" run, once per architecture, each on
a clean runner of its own: `ubuntu-22.04` with the artifact
`deb-x86_64-unknown-linux-gnu`, and `ubuntu-22.04-arm` with
`deb-aarch64-unknown-linux-gnu`. It starts:

- by hand, with the id of that build run in the `run_id` input;
- on its own after every Linux Dev Build that succeeds. The cases are then
  those of the default branch, whatever branch was built.

A job fails when run.sh exits 1 or 2. Every job has `result.json` in the
artifact `harness-linux-<arch>-result-<attempt>` (`<arch>` is `x86_64` or
`aarch64`), unless the harness could not run. A failed job also has
`harness-linux-<arch>-diagnostics-<attempt>`: `apt.log` and, per case, the
`app.log`, `app-restart.log`, `exported.txt`, `exported-state.txt`,
`state.txt`, `probe.err`, `screen.png`, `portal.log`, `portal.log.err` and
`printed.txt` it has. The job installs
`poppler-utils` for `pdftotext` and `pdffonts`, `mupdf-tools` for
`mutool` and `python3-gi` and `gir1.2-gtk-3.0` for the fake portal, and the
log of the harness step says which of them the `pdf-text`, `pdf-structure`
and portal cases used.

The jobs are red today because of known defects of the app (see
[Cases](#cases)): `txt-emoji`, `txt-utf16-bom-emoji` and `txt-big-emoji-end`
open instead of being refused, and `open-twice-before-previous` shows two
versions with the same file open.

The job installs the validators before the self-test
(`validators/install.sh`, into `$RUNNER_TEMP/validators`). After the cases,
"Validate every saved document" runs `validators/validate.py` on every OOXML
and ODF file a case saved (the copy in the folder of the case, when it is no
longer its input) and writes the table of the findings by format and cause,
with the time each validator took per file, to the job summary and to the
artifact `harness-linux-<arch>-validators-<attempt>`, with the saved files.
That step only reports; the cases with `validate` are the ones that fail.

By hand the Linux workflow also takes `release` instead of `run_id`: the tag
of a release of the public repository, whose `.deb` it tests (with
`jobs = harness`; `fetch_release.py` checks its digest). The workflows also
take `build_repository`, when the build run is in
another repository than the one the workflow runs in; `cases`, to run some
cases and not all; `jobs`, to run only `harness` or only `upgrade`; and
`previous_release`, the release the upgrade test starts from and the cases
with two versions run next to the build (`v0.18.6-alpha` by default). The
Windows and macOS workflows take the same four.

A step downloads the `.deb` of that release with `fetch_release.py` and
run.sh gets as `--previous` the path the script prints, which it prints only
once the file has the sha256 digest the release gives for it. A file with
another digest is removed, never left under its name. When the download
fails the job goes on with no `--previous` and the cases that need it are
skipped. The token of the job goes to that step only, to read the public
release: the app never runs with it.

The second job of each workflow, `upgrade-<system>`, is the
[upgrade test](#upgrade-test).

After the cases, each job measures the median time they took to open their
document, from the request to `document_ready` as `scripts/measure-open.mjs`
counts it, and `scripts/check-budget.mjs` compares it with `open_ms` in
`ci/budgets.json`. A job over its budget fails. Only `harness-linux-aarch64`
has a budget: the same builds measured between 2.7 s and 3.7 s on the x86_64
runners and between 3.1 s and 3.2 s on the aarch64 ones. The x86_64 job
prints its measure and passes.

The workflow needs nothing from a test machine: it installs the package with
`--deb` (the runner has `sudo` without a password), writes to a folder under
`$RUNNER_TEMP` with `--out`, and skips backup.sh and restore.sh because the
runner starts with no user state and is discarded after the job.

### Windows

`harness-windows.yml` ("Harness (Windows)") runs `win\run.ps1 all` against
the NSIS installer of a "Windows Dev Build" run, once per architecture, each
on a clean runner of its own: `windows-latest` with the artifact
`installer-x86_64-pc-windows-msvc`, and `windows-11-arm` with
`installer-aarch64-pc-windows-msvc`. It starts the same two ways as the Linux
workflow: by hand with the build run id in `run_id`, or after every Windows
Dev Build that succeeds.

The job makes the inputs with `gen/mkinputs.py` under `$RUNNER_TEMP`, then
starts `run.ps1 all -Installer <exe> -Inputs <dir> -Out <dir> -ClearDesktop`
as a child process, as described in [Windows](#windows), and fails when it
exits 1 or 2.

`windows-11-arm` is a Windows 11 desktop image whose user signs in for the
first time: "Choose privacy settings for your device" covers the desktop and
keeps the foreground, and every case that needs a key or a click ended in
`not-in-foreground`. `-ClearDesktop` ends the process of that screen before
the cases, and the output of run.ps1 says which process it was and what has
the foreground afterwards. A step before the harness also sets the policy
`DisablePrivacyExperience`, so the screen is not launched a second time.
The Start menu is open on that runner too, and its search box (`SearchHost`)
keeps the foreground once the privacy screen is gone: `-ClearDesktop` closes
it with Escape, before the cases and again whenever it has the foreground
when a window is about to be brought forward.
Every job has `result.json` in the artifact
`harness-windows-<arch>-result-<attempt>`, unless the harness could not run.
A failed job also has `harness-windows-<arch>-diagnostics-<attempt>`: the
output of run.ps1 and, per case, the `app.log`, `app-restart.log`,
`exported.txt` and `screen.png` it has. The output of run.ps1 says which
`pdftotext` the `pdf-text` cases used.

Before the harness, a step runs `win\cdp-check.ps1` (see
[The debugging channel](#the-debugging-channel-windows)).
The workflow gives run.ps1 `HARNESS_PAGE_INPUT=cdp`; by hand it also takes
`page_input` `keys`. A run of each can go at once: each has its own
concurrency group.
The job `selftest-windows` runs `selftest.ps1` in Windows PowerShell.

The job `msix-windows` takes the artifact `msix-sideload-test` of the same
build run instead: the sideload test packages, one `.msix` per architecture
with a fixed test identity, and the `.cer` of the certificate they were
signed with. `win\msix.ps1` trusts that certificate for the machine,
installs the package of the machine's architecture with `Add-AppxPackage` and
runs some cases with `run.ps1` against the installed package: with
`HARNESS_PACKAGE` set to its family name, the harness starts the app with
the package identity (`IApplicationActivationManager`), and reads its
settings and logs from `%LOCALAPPDATA%\Packages\<family>\`. It then checks
that every log says `packaged=<family>`, that nothing under the install
folder changed, that the V8 caches are in the package, that the app's data
is in the package's folder, and that none of the app's folders exists in the
real `%APPDATA%` or `%LOCALAPPDATA%`. An app started by package activation
does not get the variable that opens the debugging channel, so a step
before sets the policy with `cdp-check.ps1 -PolicyOnly`, and the cases type
through the page as in the harness job. It runs on `windows-2025` and
`windows-11-arm`; `msix.json`, with each check, and the `result.json` of the
cases are in the artifact `msix-windows-<arch>-result-<attempt>`.

## Windows

`win/` is the same harness for the Windows app installed from the NSIS
installer: `run.ps1`, `status.ps1`, `backup.ps1` and `restore.ps1` do what
their `.sh` namesakes do, and write `result.json` with the same schema.
`selftest.ps1` checks the parts that need no window, on any system with
PowerShell.

```
python gen\mkinputs.py C:\h\inputs           # inputs of every case, checked by sha256
win\backup.ps1 C:\h\backup                   # recovery data, recent files, window state
win\status.ps1 some-setup.exe                 # installed version, installer sha256
win\run.ps1 all -Installer some-setup.exe -Inputs C:\h\inputs -Out C:\h\run
win\restore.ps1 C:\h\backup                  # put the user state back, checked by sha256
```

`run.ps1 CASE|all [-Installer FILE] [-Inputs DIR] [-Control] [-Screenshots] [-ClearDesktop] [-Out DIR]`.
`CASE` is one case, or several in one argument, separated by spaces.
`-Installer` runs the installer silently (`/S`) first. Exit status: 0 every
case ok, 1 some case failed, 2 the harness could not run.

- The app must run on the desktop of an interactive session: keys and
  `SetForegroundWindow` need it. From a remote shell, start run.ps1 as a
  child process with its output in files, wait with a limit, and kill the
  whole tree when the limit is reached:

  ```
  $p = Start-Process powershell -PassThru `
      -ArgumentList '-NoProfile -ExecutionPolicy Bypass -File C:\h\harness\win\run.ps1 all -Inputs C:\h\inputs -Out C:\h\run' `
      -RedirectStandardOutput C:\h\run.out -RedirectStandardError C:\h\run.err
  $null = $p.Handle
  if (-not $p.WaitForExit(1800000)) { taskkill /T /F /PID $p.Id }
  $p.ExitCode
  ```

  run.ps1 writes its progress to standard error; the exit status of the child
  is that of run.ps1.
- A case ends in `not-in-foreground` when its window could not be brought to
  the foreground, after three tries: `SetForegroundWindow`, the same with the
  input of the thread that has the foreground attached, and the same with ALT
  held down. Nothing is typed then, and the detail of the case says which
  window kept the foreground: its class, title and process.
- `-ClearDesktop` is for a machine that is thrown away after the run. Before
  the cases it ends the processes whose window covers the whole screen and
  belongs to a first sign-in screen of Windows: a program named in
  `$FirstRunHosts` (`win/lib.ps1`), or the window with the foreground when its
  program is in `%WINDIR%\SystemApps` or `%WINDIR%\System32\oobe`. It also
  closes the Start menu or the Search panel (`$ShellPanelHosts`) when it has
  the foreground, before the cases and each time a window is about to be
  brought to the foreground: Escape up to three times, and then the end of
  its process. Escape is sent only when the panel has the foreground. Without
  the switch run.ps1 ends nothing and closes nothing.
- Inputs: `gen/mkinputs.py DIR` writes the input of every case to
  `DIR\CASE\` and stops when a file does not have the sha256 its case gives.
  It leaves out the cases whose `platforms` does not list the system it runs
  on; `--platform windows` makes the inputs of Windows on another system.
  On a machine without Python, run it elsewhere and copy `DIR` over;
  `-Inputs DIR` then takes the files from there.
- Copy files to the machine; do not move them. A moved file keeps its ACL.
- If the interactive session belongs to another user than the remote shell,
  grant that user the folders the shell created:
  `icacls DIR /grant USER:(OI)(CI)M /T`.
- `backup.ps1` and `restore.ps1` read `%APPDATA%` and `%LOCALAPPDATA%`: run
  them as the user of the session the app runs in. Like run.sh, run.ps1
  refuses to start while the app is running or its recovery folder has
  entries.
- run.ps1 closes the app with `WM_CLOSE`; it kills it only when a modified
  document could not be saved, or when the case is an `edit-kill-recover`.
- The `pdf-text` check reads the PDF with `pdftotext`: the one on the
  `PATH`, else the one Git for Windows has in `mingw64\bin`. run.ps1 writes
  which one, and its version, when it starts. Without either, the case ends
  in `no-pdftotext` and is not ok.
- The 17 TXT, CSV, `docx-edit-save` and `xlsx-save` cases take under
  4 minutes: about 13 s per save, 2-3 s per refused file.
  The other cases have not been timed.
- The log of an app is `js-debug-<start ms>-<pid>.log`. Windows gives the
  pid of an app that ended to a later process, so a log counts only when it
  began after run.ps1 started that pid (one second of margin).
- In a presentation the editor of a fresh profile shows a "New: GIF
  playback in slideshow mode" tip over the slide, which takes the Ctrl+S
  that follows. Before the click in the middle of the window and before
  Ctrl+S, run.ps1 presses its button through the page (`probes/close-tip.js`),
  by its class and not by its label.
- On windows-11-arm a console of `wsl.exe` ("Windows Subsystem for Linux
  must be updated ... Press any key") can open at any moment and take the
  foreground and the keys of a case. With `-ClearDesktop`, before taking the
  foreground for the app, run.ps1 and upgrade.ps1 end any `wsl.exe`.

### The debugging channel (Windows)

run.ps1 starts every app with
`WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS=--remote-debugging-port=9222`
(`HARNESS_CDP_PORT` changes the port): WebView2 adds it to the arguments of
its browser process, and the page answers the Chrome DevTools Protocol on
127.0.0.1. The app needs no change for it. `win\cdp.ps1` is the client:
`Runtime.evaluate` and the `Input` domain over the `ClientWebSocket` of .NET,
so the machine still needs nothing but PowerShell. The port is the same for
every case: the browser process of WebView2 can outlive its app for a
moment, and an app started on the same data folder with other arguments
would not get its view.

- The cases with a probe run as on Linux (see
  [The state of the page](#the-state-of-the-page-linux-and-windows)), with
  the same files of `probes/`.
- `HARNESS_PAGE_INPUT=cdp`: the click, the keys and the text of a case go
  to the page through the `Input` domain, not to the foreground window, and
  need no foreground. Native dialogs still get keys and window messages.
  Without it (`keys`, the default of run.ps1), or once the channel is found
  broken, keys go to the foreground window. The workflow uses `cdp`: a
  window that takes the foreground in the middle of a case, as the console
  of `wsl.exe` on windows-11-arm, no longer takes its keys.
- With the channel, every edit and every Ctrl+S notes in the detail of the
  case, and in the output of run.ps1, how many keydown events were sent,
  how many the page and its editor got (a listener of the capture phase),
  whether they have the focus, and where the foreground went:
  `input save (keys): sent keys=2, page keys=2 focus=true/true active=textarea#area_id, foreground kept`.
  Without the channel the note says only which way the keys went and how
  many were sent: `input edit (keys): sent keys=16, page not asked`.
- The browser process of WebView2 can outlive its app and keep files of
  its data folder open: before it removes the state, upgrade.ps1 waits 20 s
  for it and then ends it.
- WebView2 ignores the variable in an elevated process.
  `win\cdp-check.ps1 [-Installer FILE] [-Port N] [-TryPolicy]` starts the
  app once with no document and prints `/json/version`, `/json/list`, the
  address the port listens on, the command line of the browser process,
  whether the shell is elevated and what the page answers. `-TryPolicy`
  then tries the policy `AdditionalBrowserArguments` of
  `HKLM\SOFTWARE\Policies\Microsoft\Edge\WebView2`, with the name of the
  exe, and leaves it set when it works. Exit status 0 when the page answers
  on loopback only.

## macOS

`mac/` is the same harness for the app installed from the `.dmg` of the
"macOS Dev Build": `mac/run.sh`, `mac/status.sh`, `mac/backup.sh` and
`mac/restore.sh` do what their namesakes do, read the same case files and
write `result.json` with the same schema. `mac/run.sh` sources `../run.sh`
for the case logic (reading cases, generating inputs, the checks, the
result) and `mac/lib.sh` for everything that touches the system.
`mac/selftest.sh` checks it on any system with bash 4, python3 and pgrep,
Linux included, with fakes for `open`, `osascript`, `hdiutil`, `codesign`,
`ditto`, `screencapture`, `shasum` and `PlistBuddy`; it does not show that
keys reach a real window.

```
mac/backup.sh ~/harness-backup        # Application Support and Caches folders of the app
mac/status.sh some.dmg                # version from Info.plist, binary sha256, codesign, .dmg match
mac/run.sh all --dmg some.dmg         # all cases, installing some.dmg if needed
mac/restore.sh ~/harness-backup       # put the user state back, checked by sha256
mac/selftest.sh                       # no macOS needed
```

`mac/run.sh CASE|all [--dmg FILE] [--control] [--screenshots] [--out DIR]`.
Exit status as in run.sh.

- Bash 4 or later: `../run.sh` keeps a case in an associative array. Started
  with the bash 3.2 of macOS, `mac/run.sh` runs itself again with
  `/opt/homebrew/bin/bash` or `/usr/local/bin/bash` (`brew install bash`).
  The other macOS scripts work with bash 3.2.
- Permissions: the terminal or process that starts the harness needs
  Accessibility and Automation (System Events) for `osascript`, and Screen
  Recording for `screencapture`. The GitHub macOS images grant them to
  `/bin/bash` and `/usr/bin/osascript`.
- The click in the middle of the window is a click of the mouse:
  `mac/center.applescript` gives the point and `mac/click.js` (JavaScript for
  Automation) posts the pointer move, the button down and the button up as
  Quartz events, which needs the Accessibility permission. The `click at` of
  System Events is not used for it: it sends a click to the UI element it
  finds at the point, which presses a button of a page but does nothing on
  the canvas of an editor, and a presentation takes the typed text only after
  a click in its text box. When the mouse click cannot be made, the log says
  so and System Events clicks instead (`mac/click.applescript`).
- `--dmg` mounts the image with `hdiutil`, copies the `.app` to
  `/Applications/Euro-Office-Lite.app` with `ditto` when its binary differs
  from the installed one, and stops (exit 2) unless
  `codesign --verify --deep --strict` passes.
- The app is started with `open -a`; its log is
  `~/Library/Caches/org.euro-office.lite/tmp/js-debug-*.log`. `mac/follow_log.py` copies
  to the `app.log` of the case the lines that log gets after the start, and
  the standard output and error of the app, which `open --stdout --stderr`
  write next to it (`app.log.stdout`, `app.log.stderr`).
- Keys go through System Events. The xdotool names of the case files map to
  key codes in `mac/lib.sh` (`key_code`); `ctrl` presses Cmd
  (`HARNESS_MAC_CTRL=control` makes it Ctrl), and `ctrl+End` is Cmd+End.
  A case with a key that has no mapping is skipped: `"ok": true`,
  `"observed": "skipped"`, `"skipped": true` and the key in `detail`. No case
  is skipped for its keys today.
- Dialogs are the windows of the app that are not `AXStandardWindow`, and
  their sheets (`mac/windows.applescript`). A sheet, an alert or a file panel
  often has no name: its text is then the values of its static texts and the
  names of its buttons, as "Could not open file / This file is already open
  in another window. … / OK", from the elements four levels down, whatever
  their class.
- Save As to PDF types the folder into Go to Folder (Cmd+Shift+G) and
  writes the name into the name field through System Events
  (`mac/save-name.applescript`): a `/` typed into the name field opens Go to
  Folder by itself, and after Go to Folder Cmd+A does not reach the field,
  which then takes the typed name over the old one without its extension
  (`exported.pdf.docx`). When the field cannot be written, the name is typed
  over a Cmd+A and the log says so.
- The app is closed with `quit` through AppleScript, then `kill` and
  `kill -9` when it is still there after 20 s and 10 s. `edit-kill-recover`
  kills it with `kill -9` as on Linux.
- `backup.sh` saves `~/Library/Application Support/org.euro-office.lite`
  (recovery, recent files) and `~/Library/Caches/org.euro-office.lite`
  (fonts) whole; `restore.sh` removes both and puts the saved ones back.
- `button` is pressed by its accessible name: `mac/press.applescript`
  searches the window through System Events, level by level, for the first
  element whose name, description or value is the label, and clicks its
  middle. Shift+Tab is not used: in WKWebView it does not reach Edit from
  the preview.
- In a presentation, the editor of a fresh profile shows a "New: GIF
  playback in slideshow mode" tip over the slide. Before the click in the
  middle of the window, `focus_document` closes it with its "Got it" button,
  not with Escape.

## Case files

`cases/NAME.toml`, one `key = "value"` (or `key = 'value'`, taken
literally) per line, `#` comments. No other TOML syntax and no escapes.

| key | meaning |
|---|---|
| `description` | one line for humans |
| `generate` | `SCRIPT ARGS`: runs `python3 gen/SCRIPT OUT ARGS` to make the input |
| `input` | file name of the input |
| `input_sha256` | optional: the generated input must have this sha256. Left out for the deflated ZIPs of `mkdocx.py` and `mkxlsx.py`, whose bytes depend on the zlib of the Python that writes them |
| `action` | `open`, `open-save` (Ctrl+S), `open-edit-save`, `open-export-pdf`, `edit-kill-recover`, `open-twice` (see [A second window on the same file](#a-second-window-on-the-same-file)) or `start-open-dialog` (see [Open from the start screen](#open-from-the-start-screen)); on Linux and Windows also `open-probe` and `refused-probe` (see [The state of the page](#the-state-of-the-page-linux-and-windows)), and on Linux `layout-on-reopen`, `open-save-as`, `open-print`, `open-print-twice` and `start-probe` (see [Dialogs through the desktop portal](#dialogs-through-the-desktop-portal-linux)), `open-export-save` and `new-save` (see [Save As, Export and new documents](#save-as-export-and-new-documents-linux)) |
| `keys_before`, `type`, `keys_after` | for `open-edit-save`, `edit-kill-recover` and an `open-twice` with a `check`: `xdotool key` list, text typed, `xdotool key` list, after a click in the middle of the window. For `start-open-dialog`, `keys_before` is the key that opens the Open dialog |
| `first_app`, `second_app` | optional, for `open-twice` on Linux: `previous` starts that one of the two apps from the package `--previous` gives, not from the installed one. Without `--previous` the case is skipped |
| `dialog_match` | optional, for `open-export-pdf`, `open-twice` and `start-open-dialog`: an extended regex the text of the dialog the case waits for must contain. Other windows of the app are passed over, and the case goes on as if they were not there. The text is the title of the window on Linux and, on macOS, its name, the values of its static texts and the names of its buttons (`mac/windows.applescript`). run.ps1 does not read it |
| `button` | optional, for the same actions: the label of a button of the page, pressed after the click and before `keys_before`. macOS finds it by its accessible name through System Events. Linux, which has no accessibility bus on the runner, and Windows, where UI Automation does not find the buttons of the page in WebView2, press it with the keys `button_keys` in `lib.sh` and `Get-ButtonKeys` in `win/lib.ps1` give for that label |
| `check` | how a saved file is judged: `same-text`, `expected-bytes` or `zip-match`, and on Linux `xlsx-model` and `zip-xpath` (see [Validators](#validators-linux)); for `open-export-pdf`, `pdf-text` or, on Linux, `pdf-structure`; for `open-save-as`, `zip-match`; for `open-print`, `pdf-text` |
| `dialog`, `portal_response`, `portal_file`, `portal_delay_ms`, `save_as` | on Linux: the native dialog answered by a fake desktop portal, and the name Save As gives (see [Dialogs through the desktop portal](#dialogs-through-the-desktop-portal-linux)) |
| `expected_generate`, `expected_sha256` | for `expected-bytes`: the generator of the file the save must write, and optionally its sha256 |
| `match_N` | for `zip-match`: `PART REGEX`, an extended regex the zip part must contain; for `pdf-text`: `REGEX`, an extended regex a line of the PDF's text must contain; for `pdf-structure`, `xlsx-model` and for a `probe`: `REGEX`, an extended regex a line of the state must contain; for `zip-xpath`: `PART PATH`, an ElementTree path that must find an element of the part. A case judged by a state needs at least one |
| `save_format_keys` | optional, for the actions that save through Save As: keys pressed in its panel of formats before Return, which starts on the format the document is saved in (`Tab` moves to the next format) |
| `save_as_typed`, `title_match`, `log_match`, `kept_part`, `kept_match`, `new_document`, `new_document_format` | on Linux, see [Save As, Export and new documents](#save-as-export-and-new-documents-linux) |
| `validate` | optional, with `zip-match`, `xlsx-model` or `zip-xpath`, on Linux: `ooxml` or `odf`. Once the check passed, the saved file goes through that validator, and a finding `validators/known.tsv` does not have fails the case |
| `probe`, `do`, `do_after_restart`, `probe_seconds` | on Linux and Windows: what the case asks the page (see [The state of the page](#the-state-of-the-page-linux-and-windows)) |
| `platforms` | optional: the systems the case is for, among `linux`, `windows` and `macos`, separated by spaces. Without it the case is for every system. On another system the case is skipped: `"ok": true`, `"observed": "skipped"`, `"skipped": true`, with the reason in `detail`, and the app is not started |
| `expect` | the outcome that makes the case ok |
| `control_expect` | optional: the outcome with `--control`, for a build without the fix. A case written with the result of today, because its fix is in a branch that is not merged, has there the outcome of a build with the fix, and its comment says what to change when the branch is merged |
| `screenshot` | `on-failure` or `always` |

A case waits up to 120 s for the app log to say how the open went. Ready:
`Document ready` from an editor, or `[OPEN] markdown success` for a `.md`,
which opens on the Markdown page and has no editor to say it. Failed:
`[OPEN] failed` or `[OPEN] markdown failed:`; on Windows also `errorCode=`
in the log or a native dialog.

Outcomes:

- `rejected-with-dialog`: the open failed (see above), a dialog opens and the
  file is unchanged. `rejected-without-dialog` and `rejected-but-file-changed`
  otherwise.
- `opens`: the document is ready (action `open`).
- `opens-whole`, `opens-empty`, `saved-changed` (`same-text`): after Ctrl+S
  the file is the same as the input, has nothing but a BOM and line breaks,
  or is something else.
- `saved-as-expected`, `saved-changed` (`expected-bytes`): the saved file is
  byte for byte the expected one, or not.
- `saved-as-expected`, `saved-missing-content` (`zip-match`, `xlsx-model`,
  `zip-xpath`). `model-failed`: openpyxl could not read the file, or the case
  has no `match_N`. `xpath-failed`: a part is missing or is not XML, or a path
  does not read.
- `saved-invalid` (`validate`): the check passed and the validator found
  something `validators/known.tsv` does not have, or could not read the file;
  `detail` names the first three. `no-validator`: `validate.py` found no
  validator under `$HARNESS_VALIDATORS`. A case that passes says in `detail`
  the causes of its known findings. On Windows and macOS `validate` is not
  run, and `detail` says so.
- `save-not-written`: within 30 s Ctrl+S neither changed the file nor, for a
  `.md`, left a new `[SAVE] markdown` line in the log. The editors do not
  write a document with no changes, so a case that needs a save types
  something first.
- `saved-unchanged`, `save-failed` (a `.md`): a `[SAVE] markdown success`
  line logged after the Ctrl+S and the file byte for byte as before, or a
  new `[SAVE] markdown failed:` line. Lines already in the log before the
  Ctrl+S do not count.
- `exported-as-expected`, `exported-missing-content` (`pdf-text`): every
  `match_N` is in the text of the PDF, or not. `exported-not-pdf`: the file
  does not start with `%PDF-`. `no-pdftotext`: the harness found no
  `pdftotext`; run.sh and run.ps1 write which one they use when they start.
- `export-no-dialog`: no Save As dialog within 20 s of Ctrl+Shift+S and Return.
  `export-not-written`: no PDF within 120 s of the name being typed.
- `recovery-offered`, `recovery-not-offered` (`edit-kill-recover`): the log
  of the app started after the kill has `[RECOVER] candidates=N` with N at
  least 1, or not. `recovery-not-started`: the log of the first start has no
  `[RECOVER] begin session=`. `recovery-not-written`: the changes file of
  that session was still empty 30 s after the edit.
- `state-as-expected`, `state-mismatch` (a `probe`): every `match_N` is in a
  line of what the probe answered, or not; `detail` names those not found.
  `probe-failed`: the inspector named no page, or the probe threw; `detail`
  has the reason, for instance a name of sdkjs the probe reads and the page
  does not have. `do-failed`: the function of `do` or `do_after_restart`
  threw, or did not answer `OK`. `no-inspector`: no `ci/eo-inspect.py`.
  `recovery-not-opened`: Recover was pressed and no editor said it was ready.
- `exported-as-expected`, `exported-missing-content` (`pdf-structure`) as for
  `pdf-text`; `no-pdffonts`, `no-mutool`: the tool is not there;
  `pdf-check-failed`: a tool could not read the PDF.
- `second-refused-open-elsewhere` (`open-twice`): the log of the second app
  says the file is open in another window, the second app shows a dialog,
  the first app still has its window and the file is as it was; with a
  `check`, the first app then saved what the case typed.
  `second-refused-without-dialog`: the log line and no dialog.
  `second-opens`: the second app opened the file too. `second-open-failed`,
  `second-open-timeout`, `second-launch-failed`. `first-closed`,
  `first-file-changed`: the first app did not hold. `first-OUTCOME`: the
  save of the first app ended in that outcome, for instance
  `first-save-not-written`.
- `no-start-screen` (`start-open-dialog`): the log of an app started with no
  document has no `[RECOVER] candidates=N` within 60 s. `open-no-dialog`: no
  Open dialog after the key was pressed three times. On Windows also `open-dialog-stays`:
  the dialog was still there 20 s after the path was typed.
- `saved-as-expected`, `saved-missing-content` (`open-save-as`, `zip-match`)
  as for a save; `save-as-asked`: a dialog of the app came up instead of the
  file. `export-no-dialog` and `export-not-written` as for the PDF export.
- With the fake portal (`dialog = "portal-mock"`): `portal-not-used`, the
  dialog of GTK opened instead of a call to the portal; `portal-not-started`,
  the bus or the fake portal did not start. After an answer with no file
  (`portal_response` `cancel` or `empty`): `kept-without-file`, the app is
  still there, opened and wrote nothing, and the keys of the action asked the
  portal a second time; `crashed-without-file`, the app ended;
  `stuck-without-file`, it did not ask again; `opened-without-file`,
  `wrote-without-file`.
- `printed-as-expected`, `printed-missing-content`, `printed-not-pdf`
  (`open-print`): as for `pdf-text`, on the PDF that Print handed the
  portal. `print-no-dialog`: no PreparePrint within 120 s of Ctrl+P.
  `print-not-sent`: the dialog was accepted and no Print followed within
  60 s; `print-empty`: it handed over an empty file. `print-cancelled`: the
  dialog was cancelled, the log says so and nothing went to Print or to the
  PDF viewer; else `printed-after-cancel`, `viewer-after-cancel` or
  `print-cancel-not-logged`. `open-print-twice` also:
  `second-print-not-refused`, `second-print-refused-without-dialog`,
  `second-print-asked`.
- `skipped`: the case is not for this system (`platforms`), or needs
  `--previous` and has none.
- `open-timeout`, `launch-failed`, `no-input`, `bad-case-file`.

### Export to PDF

`open-export-pdf` opens the input, presses Ctrl+Shift+S (Save As), which
opens the panel of formats on the document's own, and Return, which opens the
native dialog with that format. It types the path of `exported.pdf`, in the
folder of the case, into the dialog, then Return. The app takes the format
from the extension of the name: a typed extension wins over the one picked,
and a PDF is always a copy.
The case waits until the file has content and its sha256 holds for two
seconds. The text `pdftotext` reads from it is kept as `exported.txt`.

### Save As, Export and new documents (Linux)

- `open-save-as` without the fake portal types `save_as_typed`, when the case
  has it, in place of `save_as`: a name with no extension, which the app
  completes with the format picked in the panel; the case still expects
  `save_as`. With `title_match`, once the file is as expected, the title of
  the window must match that extended regex within 10 s, or
  `title-not-of-saved-file`: the window edits the file it saved.
  With `log_match`, the app log must then have a line that matches that
  extended regex, or `log-mismatch`: the bridge logs the formats it gives the
  dialog as `[SAVE] dialog filters=odt` (`new-save` reads it too). On Linux
  the name typed is followed by Return a second time when the dialog is still
  up 3 s later.
- `open-export-save`: the `do` of the case (`file-export.js FORMAT`) opens
  File > Export and presses a format in its panel; the name of `save_as` goes
  into the dialog and the copy is judged by the check of the case. The case
  then edits the document (`type`, `keys_after`) and presses Ctrl+S: the
  document must change, still have the part `kept_part` (it kept its format)
  and have `kept_match` (`PART REGEX`), and the copy must not change.
  Outcomes: `exported-then-saved`, or `copy-written-again`,
  `document-format-changed`, `document-not-saved-here`, and those of a save.
- `new-save`: the app starts with `--new-document` and `new_document` (`word`,
  `cell` or `slide`) and no input; the case types into the blank document and
  Ctrl+S opens the dialog, where `save_as_typed` goes; the file the case
  expects is `save_as`, judged by its check. `new-document-failed` when the
  blank document does not open.
- `new_document_format` (`ooxml` or `odf`): written to
  `new-document-format.json` in the config folder before the app starts, and
  the user's file is put back after the case, as for the fake portal.

### Recovery after a kill

`edit-kill-recover` opens the input and reads the id of its recovery session
from `[RECOVER] begin session=ID` in the log. It edits the document like
`open-edit-save`, then waits until `recover/ID/changes/changes0.json` in the
config folder of the app has content and its sha256 holds for two seconds.
It kills the app (`kill -9`, `Stop-Process -Force`) and starts it again with
no document; the log of that second start is `app-restart.log`. The case is
judged by the `[RECOVER] candidates=N` line the start screen leaves there.
Without a `probe` it does not press Recover, so it does not show that the
typed text comes back; with one, on Linux and Windows, it does (see below). The second
app is closed and the recovery folder is emptied, as after every case.

### A second window on the same file

`open-twice` opens the input and, once it is ready, starts a second process
of the app on the same file: on macOS with `open -n`, as `open` alone hands
the file to the process that is already running. The log of the second
process is `app-second.log`. The second process must log
`[OPEN] the file is open in another window` and show its dialog; it is then
ended, so that no key goes to its window. The first process must still be
there with its window, and the file as it was. A case with
`check = "zip-match"` then edits the document in the first process like
`open-edit-save`, saves with Ctrl+S and checks the saved file.

On Linux `first_app = "previous"` or `second_app = "previous"` starts that
process from an earlier version, the one `run.sh --previous FILE` unpacks.
The log of a first process of an earlier version is `app-previous.log`, not
`app.log`, so its open times stay out of the open time budget.

### Open from the start screen

`start-open-dialog` starts the app with no document and waits for its start
screen (`[RECOVER] candidates=N` in the log). It gives the page the focus
with a click where the start screen has nothing to press, presses
`keys_before` (Ctrl+O; Cmd+O on macOS) and types the path of the input into
the native Open dialog. The click and the key are tried up to three times,
7 s apart, until the dialog is there: a page that has just loaded may not
have the focus of the window yet. The document must then open in that
window, as for `open`.

- Linux: the click is near the bottom left corner of the window; Ctrl+L
  gives the GTK dialog its location field. The Return after the path may
  only close the list of completions: a dialog that is still shown two
  seconds later gets a second one.
- Windows: the click is near the top left corner, under the title bar: the
  bottom of the window can be under the taskbar. The path goes into the
  name field of the dialog with window messages: one `WM_CHAR` per
  character to its first visible Edit (with `WM_SETTEXT` alone the Save As
  dialog keeps the name it offered), then `WM_COMMAND` with the id of its default button
  (IDOK), whatever its label. No key and no foreground are needed. Typed
  keys are the fallback, and the detail of the case says which was used.
  The Save As dialog of `open-export-pdf` gets its name the same way.
- macOS: the click is near the top left corner (`mac/corner.applescript`);
  the path goes into Go to Folder (Cmd+Shift+G), which selects the file,
  and a second Return opens it.

### Dialogs through the desktop portal (Linux)

Inside a Flatpak the file dialogs and the print dialog of the app go through
the desktop portal (`org.freedesktop.portal.*`). A case with
`dialog = "portal-mock"` makes the app use it outside a Flatpak too, against
a fake portal that answers by itself, with no window and no key:

- The case gets a session bus of its own, from `portal/bus.conf`: it starts
  no service on demand, so a call to any other service fails at once.
  `portal/fake_portal.py` owns `org.freedesktop.portal.Desktop` there.
- The app is started on that bus instead of the one `dbus-run-session` gives
  it, with `GTK_USE_PORTAL=1`: rfd opens a `GtkFileChooserNative`, and GTK
  3.24 sends it to the portal when that variable is 1, as it does inside a
  sandbox. The print dialog is the app's own call to
  `org.freedesktop.portal.Print` (`src-tauri/src/print_portal.rs`), which it
  makes with or without the variable.
- GLib then takes the proxy and the state of the network from the portal
  too, as in a Flatpak: GLib 2.72 (Ubuntu 22.04) by `GTK_USE_PORTAL`, GLib
  2.76 and later by `GIO_USE_PORTALS`, which the case also sets. The fake
  portal answers no proxy and a network that is up: without that, the remote
  inspector of WebKit does not connect on Ubuntu 22.04.
- The portal writes each call and each answer to `portal.log` in the folder
  of the case, and the case waits for those lines instead of a window.
  Without the call, a dialog of GTK is a portal that was not used
  (`portal-not-used`), never a pass.

| key | meaning |
|---|---|
| `dialog` | `portal-mock`; the only value |
| `portal_response` | what the file chooser answers: `file` (the default: the file the action would type into the dialog), `empty` (success with an empty `uris`, what the portal of a Flatpak without its document portal sends, #85) or `cancel`. `cancel` also cancels the print dialog, which is accepted otherwise |
| `portal_file` | optional: the name, in the folder of the case, the file chooser answers with instead; `.` is that folder |
| `portal_delay_ms` | how long the portal waits before it answers, 0 by default |
| `save_as` | for `open-save-as`: the name Save As gives, in the folder of the case; its extension picks the format |

The actions answer as they would through the dialog of GTK: Open from the
start screen gets the input, the PDF export `exported.pdf` and
`open-save-as` the name of `save_as`. After an answer with no file, the case
waits 3 s, presses the keys of the action again and needs a second call: an
app that stopped taking keys is not one that took the answer.

- `open-save-as`: Ctrl+Shift+S, `save_format_keys` and Return in the panel
  of formats, and the name of `save_as`. Without the fake portal it is typed
  into the dialog of GTK, as for the PDF export.
- `open-print`: Ctrl+P prints without the panel. The app writes the PDF, then
  calls PreparePrint; the fake portal accepts with a token and keeps the file
  that Print hands over as `printed.pdf`, judged by `pdf-text`
  (`printed.txt` keeps its text).
- `open-print-twice`: Ctrl+P a second time while the print dialog of the
  first is up (a `portal_delay_ms` of a few seconds keeps it there). The app
  must refuse it with its notice and not call PreparePrint again; the notice
  is closed, and the first print must then print.
- `start-probe`: the app starts with no document; on its start screen, the
  `do` of the case, then its probe (see [The state of the page](#the-state-of-the-page-linux-and-windows)).
  `portal-pick-folder` presses Choose of the documents folder with
  `start-choose-folder.js`, the portal answers the folder of the case
  (`portal_file = "."`) and `start-folders.js` reads the folder the settings
  show.

A portal case keeps `default-folders.json` of the config folder of the app
and puts it back after the case, as it was or absent: `backup.sh` does not
save it, and the folder dialog changes it.

`selftest.sh` checks the fake portal without the app
(`portal/test_fake_portal.py`): the calls as `print_portal.rs` makes them,
the delay, a bus that starts nothing, and, with `Xvfb` and the GTK 3 of
`python3-gi`, a `GtkFileChooserNative` with `GTK_USE_PORTAL=1` that opens,
saves, picks a folder, is cancelled and gets an empty `uris`. It also checks
what run.sh makes of each answer, with the app replaced by stubs.

### The state of the page (Linux and Windows)

A case with a `probe` asks the page of the app what it holds, through the
remote inspector of WebKitGTK: the app is started with
`WEBKIT_INSPECTOR_SERVER` and `WEBKIT_INSPECTOR_HTTP_SERVER` on the loopback
interface (ports `$HARNESS_INSPECT_SOCKET_PORT` and `$HARNESS_INSPECT_PORT`,
2999 and 3000 by default), and `evaluate.py` evaluates JavaScript in its
page with the protocol code of `ci/eo-inspect.py`. The app needs no change
for it, and only a case with a `probe`, or one that types into a
presentation, is started that way. The case is
judged by lines of text the page gives, not by the bytes of a saved file and
not by a screenshot. On Windows the same functions go through the debugging
channel of WebView2 (see [The debugging channel](#the-debugging-channel-windows)).
macOS has no such channel: these cases are for `linux`, `windows` or both.

| key | meaning |
|---|---|
| `probe` | `FILE ARGS`: `probes/FILE` holds one JavaScript function, called with the arguments, the editor (`Asc.editor` of the frame the page names `frameEditor`, or null), its window and `need`; it answers lines of text, by convention `key=value`. The last answer stays in the folder of the case as `state.txt` |
| `do` | for `layout-on-reopen`, sets preferences before the restart. Optional for `open-probe`, a function of `probes/` called before the probe, to act on the editor through its API instead of the keyboard; it must answer a text that starts with `OK` |
| `do_after_restart` | for `layout-on-reopen`, opens Layout on the reopened document. For `edit-kill-recover`, acts on the start screen after the kill |
| `probe_seconds` | optional: how long the probe is asked again until every `match_N` is there (30 by default); the editor settles a moment after it says it is ready |

- `open-probe`: the document opens; then the keys of the case, if it has
  any, its `do`, and the probe.
- `refused-probe`: the open is refused with its dialog and the file is as it
  was, as for `rejected-with-dialog`; the dialog is closed and the probe
  says what the page shows. A document that opens ends in `opens`.
- `layout-on-reopen` (Linux only) opens the DOCX in a disposable profile,
  saves the ruler and spacing preferences, closes the app and opens the same
  file again. The case requires the original file hash, the expected window
  in focus, a clean close and a screenshot. The two cases
  `docx-layout-inch` and `docx-layout-pt` check the left and right indents
  and the space before and after the paragraph. The probe waits for two
  animation frames and two matching readings of all four visible fields.
  It checks the center of each field inside the editor. It does not examine
  the screenshot or detect windows covering the whole editor.
  A stable wrong value gives `state-mismatch`. Fields that remain hidden
  or unstable give `layout-controls-unavailable`.
- `edit-kill-recover` with a `probe`: once the start screen has the document
  to offer, `do_after_restart` presses Recover, the case waits for the
  editor and the probe asks it for the document.
- A case that types into a presentation: the editor of a fresh profile shows
  a "New: GIF playback in slideshow mode" tip over the slide, which takes the
  click and the keys. Before the click in the middle of the window,
  `focus_document` presses its "Got it" with `press-tip.js`, as the macOS
  harness does by its accessible name.

A probe reads names of sdkjs that are not a public API. It takes each of
them with `need(ROOT, "a.b")`, which throws an error that names the first
name that is not there: on another sdkjs the case ends in `probe-failed`
with that name, it does not pass with less to compare. A case with a
`probe` saves nothing, so its window gets 5 s to close, not 20, before the
harness ends the app (`app close: forced` in `detail`): a document a `do`
changed or Recover brought back asks before it closes.

The lines each probe answers:

```
sheet-cells.js B1          B1.text=0.25
                           B1.style=Totals
                           B1.font=Arial 14 bold            family, size, bold, italic, underline
                           B1.format=0.00
                           B1.fill=FFFF00                   or none
                           B1.border.bottom=Thin FF0000     left, top, right, bottom; or none
                           col.B.px=64                      at 100 % zoom
                           col.B.mm=16.93
fonts.js U+263A family:X   fonts=44
                           font=Liberation Sans             one line per family
                           pick.U+263A=DejaVu Sans          or none
                           drawn.U+263A=yes                 no: the picker named no family
                           family.X=listed                  or missing; a + in the name is a space
word-text.js               pages=3
                           text=1 Preface heading           one line per paragraph; a tab reads " | "
start-screen.js            start=shown                      or hidden behind an editor
                           background=gradient              or plain: the page background
                           start.inert=false                true while an open keeps it from clicks
                           opening=idle                     or active
                           editor=none                      or open
                           create=word cell slide           the editors its buttons create
                           open.button=enabled              or disabled
                           recover=hidden                   or shown
                           recover.items=0
                           recover.item=NAME                one line per document offered
start-folders.js           documents.folder=PATH            empty when none is set
                           templates.folder=PATH
```

| probe | answers |
|---|---|
| `sheet-cells.js REF...` | for each cell: text, cell style, font, number format, fill, the border of each side with style and colour; for its column: width in px and mm |
| `fonts.js U+XXXX... family:NAME...` | the font families the editor has, the family it takes for each code point (`none`, `drawn=no`: the picker named no family) and whether each family asked for is listed |
| `word-text.js` | pages of the document and its text, with the numbers of numbered paragraphs and the results of the fields |
| `start-screen.js` | whether the start screen is shown and takes clicks, whether something is opening, whether the page holds an editor, whether the page background is plain or has its gradients, and the documents offered for recovery |
| `word-layout.js` | `seed` saves preferences, `show` opens Layout, `read` returns the four measurements. Each takes `inch` or `pt` as its second argument. |
| `word-update-fields.js` | for `do`: updates every field of the document |
| `sheet-style-border.js NAME SIDE STYLE RRGGBB` | for `do`: gives one side of a cell style a line and a colour, as the cell style dialog does |
| `start-click.js recover\|discard` | for `do_after_restart`: presses that button of the first recovered document |
| `press-tip.js LABEL` | for the harness: presses the button of the tip shown over the editor, when its text is LABEL (`+` for a space) |
| `close-tip.js` | Windows, before typing: presses the button of every tip the editor shows over the document |
| `start-folders.js` | the default folders the settings of the start screen show |
| `start-choose-folder.js documents\|templates` | for `do`: presses Choose of that default folder, which opens the folder dialog |

### Validators (Linux)

The second check of a saved file: whether other programs can read it. It
does not compare the file with what was typed; the check of the case does.

```
validators/install.sh ~/eol-validators          # once; $HARNESS_VALIDATORS names the folder
python3 validators/validate.py --summary table.md saved.docx saved.ods
```

`install.sh` puts in the folder, each at a fixed version and checked by its
sha256, and nothing else: `bin/ooxml-validator`, OOXML-Validator v2.1.6 (the
`OpenXmlValidator` of the Open XML SDK) from its GitHub release, through
`fetch_release.py`; `bin/odfvalidator`, odfvalidator 0.13.0 of the ODF
Toolkit from Maven Central, which needs java 11 or later; and `bin/python`,
python3 with openpyxl 3.1.5 (`validators/requirements.txt`, pip with
`--require-hashes`). Linux x64 and arm64 only.

`validate.py FILE...` takes each file by its extension: DOCX, XLSX, PPTX and
their templates to OOXML-Validator, checked as `Microsoft365`; ODT, ODS, ODP
and theirs to odfvalidator with `-e` (extended conformance, which allows the
`loext:` and `calcext:` LibreOffice writes) and `-w`. Before either, the
package must be a whole ZIP with every CRC right and the parts every document
has: odfvalidator reads a ZIP cut after its first parts and finds nothing
wrong. It prints one line per finding: file, `known` or `new`, cause, tool,
part, where (the XPath OOXML-Validator gives, without indices, or `-`), rule
and message. Exit status: 0 no new finding, 1 some, 2 no
validator.

`validators/known.tsv` lists what x2t writes in every save of that kind, one
line per rule of a cause: tool, formats, part and where (fnmatch), rule (the
`Id` of OOXML-Validator, the severity of odfvalidator, or `*`), a Python regex
the whole message must match, the cause, the reason and an issue. The lines of
one cause give one reason. A finding no
line covers is new, and so is a file the validator could not read (a Fatal
of odfvalidator, a package that is not whole), whatever the list says.
`--summary` lists the lines no file showed, to be removed.

Two checks read the saved file with a second implementation instead of
regexes on the XML, which depend on the order x2t writes attributes in:

- `xlsx-model`: `xlsx_model.py` gives what openpyxl reads, one `key=value`
  per line, kept as `model.txt` in the folder of the case; each `match_N` is
  an extended regex a line must contain. Cells of the first sheet are named
  `A1`, of the others `Sheet!A1`; an indexed colour reads as the ARGB of the
  palette, as x2t writes a colour of the default palette by its index.

  ```
  A1.value=1234.5   A1.type=n   A1.style=Totals   A1.font=Arial 14 bold
  A1.font.color=FF0000FF   A1.format=#,##0.00   A1.fill=FFFFFF00
  A1.border.bottom=thin FFFF0000   A1.align=center top wrap   col.B.width=12.5
  style.Totals.builtin=none   style.Totals.font=...   (and the other keys of a cell)
  ```
- `zip-xpath`: `zip_xpath.py` looks for each `PART PATH`, a path of the XPath
  subset of Python's ElementTree relative to the root of the part, with the
  prefixes it lists (`w`, `x`, `p`, `a`, `office`, `table`, `text`, `style`
  and others): `content.xml .//table:table-row[1]/table:table-cell[1][@office:value='1234.5']`.
  It needs nothing but python3.

Both are for Linux alone today: `win/run.ps1` reads neither, and the macOS
job installs no openpyxl. `xlsx-save`, `xlsx-cell-style-roundtrip` and
`ods-open` use them, and their former form with regexes stays for Windows
and macOS as `xlsx-save-zip`, `xlsx-cell-style-roundtrip-zip` and
`ods-open-zip`, to merge when those systems read the new checks.

### The structure of a PDF (Linux)

`check = "pdf-structure"` judges an exported PDF by lines of text made from
three tools, kept next to the PDF as `exported-state.txt`:

```
font=Liberation Sans type=CID TrueType embedded=yes subset=yes unicode=yes
fonts=1
fonts.not-embedded=0
glyphs=18
notdef=0
text=Symbols: ☺ → ✓
```

- `font=` lines and their two counts come from `pdffonts`; the six letters
  that tag a subset are left out of the name.
- `glyphs=` and `notdef=` come from `mutool trace`: how many glyphs the
  pages draw and how many of them are glyph 0, the box a font draws for a
  character it does not have (`.notdef`). A `notdef.font=NAME COUNT` line
  follows for each font with one. `pdftotext` does not tell such a glyph: it
  gives the character the PDF says the glyph stands for.
- `text=` lines are the text `pdftotext` reads. x2t leaves out of the PDF,
  glyph and text, a character no font of the system has, so a symbol that
  must be there needs its `text=` match.

`mutool` names glyph 0 `.notdef`, or `0` in a font without glyph names; a
font that gives glyph 0 another name is not counted.

## Cases

A TXT or CSV case that saves first changes the document: `Z` typed at the end
of the last line of a TXT, or added to the last cell of a CSV. The save must
then be the input with that `Z` and nothing else changed.

A Markdown case does the same on the Markdown page, which opens in preview:
the case presses its Edit button (`button = "Edit"`), and its keys wait for
the editor with lone Shift presses and go to the end with Ctrl+End. The `Z` lands after the final line break, so the save must be the
input with `Z` appended (`gen/mkmd.py`).

The inputs `gen/mkooxml.py`, `gen/mkodf.py` and `gen/mkcfb.py` write are
stored ZIPs (no compression) or plain bytes, so each has the same sha256 on
every system. A template (`.dotx`, `.xltx`, `.potx`) is only opened: Ctrl+S
writes in place the formats of `SAVE_IN_PLACE_EXTENSIONS`
(`src-tauri/src/file_dialogs.rs`), and the others go through Save As.

`txt-emoji`, `txt-utf16-bom-emoji` and `txt-big-emoji-end` are for Windows and
macOS, where the app still refuses a TXT with a character above U+FFFF. On Linux
it opens such a file from a UTF-16 copy, and the cases with the suffix
`-linux` check the save. The three pairs merge when Windows and macOS open it.

`open-twice-before-previous` fails today: an earlier version started on a
file the installed app has open opens it too. Versions before 0.18.6 look
for the open files of other windows only in the temp folder, where they
kept their own, and 0.18.6 announces its file in the cache folder. The case
stays red until the installed app is also seen by earlier versions; its
`control_expect` is what happens today.

The cases that save a DOCX, PPTX, XLSX, ODT, ODP or ODS (`docx-edit-save`,
`docx-empty`, `open-twice`, `pptx-edit-save`, `xlsx-save`,
`xlsx-cell-style-roundtrip`, `odt-open`, `odp-open`, `ods-open` and
`ods-column-without-style`) also have `validate`: on Linux, a finding of the
validators that `validators/known.tsv` does not have fails them.

One case is written with the result of today, and is ok with it:
`ods-column-width`, a known defect with no fix yet. It fails when its fix
arrives, and the comment of its file says what to change then. Its
`control_expect` is the outcome of a build with the fix.

| case | input | ok when |
|---|---|---|
| `csv-bmp` | UTF-8 CSV, every character inside the BMP | saved with the `Z`, byte for byte |
| `csv-emoji` | UTF-8 CSV with an emoji and U+20000 | saved with the `Z`, byte for byte |
| `csv-emoji-bom` | the same CSV with a UTF-8 BOM | saved with the `Z`, BOM kept |
| `csv-emoji-crlf` | the same CSV with CRLF | saved with the `Z`, CRLF kept |
| `csv-emoji-utf16le-bom` | the same CSV in UTF-16 LE with a BOM | saved with the `Z`, encoding and BOM kept |
| `csv-html-emoji` | `html-emoji.csv`: first cell `<html>`, and an emoji | opens as a sheet; saved with the `Z`, byte for byte |
| `csv-lje` | UTF-8 CSV whose first character is U+0409 | saved with the `Z`, byte for byte |
| `docx-document-cut` | DOCX whose `word/document.xml` ends inside its second paragraph, in a whole ZIP | refused with the open error dialog, file unchanged |
| `docx-document-missing` | DOCX without the `word/document.xml` its `_rels/.rels` names | refused with the open error dialog, file unchanged |
| `docx-document-text` | DOCX whose `word/document.xml` is plain text | refused with the open error dialog, file unchanged |
| `docx-edit-save` | DOCX with three paragraphs | the saved XML has the typed word and the paragraphs |
| `docx-empty` | DOCX with a whole `word/document.xml` and no paragraph | opens; the saved XML has the typed word |
| `docx-encrypted` | `.docx` that is a CFB with the `EncryptionInfo` and `EncryptedPackage` streams of a document with a password; the streams hold filler | refused with the open error dialog, file unchanged |
| `docx-export-pdf` | DOCX with one paragraph | the text of the exported PDF has the paragraph |
| `docx-fonts-glyphs` (Linux) | the DOCX of `docx-export-pdf` | the editor lists Liberation Sans, Serif and Mono, Carlito and EOLite Emoji, and has a font for A, U+263A, U+2192, U+2713 and U+1F44D |
| `docx-fonts-glyphs-windows` (Windows) | the DOCX of `docx-export-pdf` | the editor lists Liberation Sans, Serif and Mono and Carlito, and has a font for A, U+263A, U+2192, U+2713 and U+1F44D. EOLite Emoji is not asked for: Windows scans it only when no font of the system has the emoji |
| `docx-plain-background` (Linux, Windows) | the DOCX of `docx-export-pdf` | with the editor shown, the page background is plain, without its gradients |
| `docx-open-dialog` | DOCX with one paragraph | opens from the start screen with Ctrl+O and its path typed into the Open dialog |
| `docx-plain-text` | `.docx` that holds plain text | refused with the open error dialog, file unchanged |
| `docx-recover` | DOCX with two paragraphs | after typing and a kill, the next start gets the document to offer for recovery |
| `docx-recover-text` (Linux, Windows) | the DOCX of `docx-recover` | after typing, a kill and Recover pressed on the start screen, the editor holds the typed text after the text of the file |
| `docx-refused-start` (Linux, Windows) | the DOCX of `docx-truncated-zip` | refused with the open error dialog; with the dialog closed the start screen is shown with its gradients, takes clicks, holds no editor and offers nothing to recover |
| `docx-symbols-export-pdf` (Linux) | DOCX in Liberation Sans with U+263A, U+2192, U+2713 and two emoji (`gen/mkdocxsymbols.py`) | the exported PDF embeds Liberation Sans as a subset that maps to Unicode, leaves no font out, has no glyph 0 and has U+263A and U+2192 in its text |
| `docx-toc-fields` (Linux, Windows) | DOCX with a table of contents, two numbered headings in sections numbered in roman and arabic, and a caption `STYLEREF 1 \s`-`SEQ` (`gen/mkdocxtoc.py`) | after the fields are updated the headings are numbered 1 and 2, the second is on page 1 and the caption reads `Figure 2-1`. Today: the contents give the page of the first heading as `2`, not `ii` |
| `docx-truncated-zip` | the first half of a DOCX: a ZIP without its central directory | refused with the open error dialog, file unchanged |
| `docx-xlsx-content` | `.docx` that is an XLSX | refused with the open error dialog, file unchanged |
| `dotx-open` | DOTX template with one paragraph | opens |
| `md-crlf` | Markdown with CRLF | saved with the `Z`, CRLF kept |
| `md-emoji` | UTF-8 Markdown with an emoji and U+20000 | saved with the `Z`, byte for byte |
| `md-mixed-eol` | Markdown with CRLF, LF and a lone CR mixed | Ctrl+S without edits logs a save and keeps every byte (`saved-unchanged`) |
| `md-reject` | Markdown in Latin-1, not UTF-8 | refused with the open error dialog, file unchanged |
| `md-utf8` | UTF-8 Markdown, no BOM | saved with the `Z`, byte for byte |
| `md-utf8-bom` | the same Markdown with a UTF-8 BOM | saved with the `Z`, BOM kept |
| `odp-open` | ODP with one page covered by a text box | the saved `content.xml` has the typed word and the text |
| `ods-column-width` (Linux, Windows) | ODS with the column widths and the font name LibreOffice writes (`gen/mkodscols.py`) | the cells read back. Today: the font keeps the apostrophes of `'Liberation Sans'`, and the columns, 85, 132 and 189 px wide in LibreOffice, come out wider |
| `ods-column-without-style` | the ODS of `ods-open`: its first column names no column style | column A is visible: the text typed in A2 is saved in the first cell of row 2 |
| `ods-open` (Linux) | ODS with a number in A1 and a text in B1 | after typing in A2, `content.xml` has the number in the first cell of row 1, the text in the second and the typed text in the first of row 2 (`zip-xpath`); odfvalidator finds nothing new |
| `ods-open-zip` (Windows, macOS) | the same ODS | after typing in A2, row 1 keeps its values (regexes on `content.xml`) |
| `odt-open` | ODT with one paragraph | the saved `content.xml` has the typed word and the paragraph |
| `open-twice` (Linux, Windows) | DOCX with two paragraphs | a second app on the same file refuses it with a dialog; the first app then types a word and saves it |
| `open-twice-after-previous` (Linux, `--previous`) | the same DOCX | an earlier version has it open: the installed app refuses it with a dialog |
| `open-twice-before-previous` (Linux, `--previous`) | the same DOCX | the installed app has it open: an earlier version refuses it with a dialog. Today: it opens it too |
| `potx-open` | POTX template with one slide | opens |
| `pptx-edit-save` | PPTX with one slide covered by a text box | the saved slide has the typed word and the text |
| `txt-big-emoji-end` (Windows, macOS) | TXT over 64 KiB, an emoji only in its last line | refused with the open error dialog |
| `txt-big-emoji-end-linux` (Linux) | the TXT of `txt-big-emoji-end` | saved with the `Z`, byte for byte |
| `txt-bmp` | UTF-8 TXT inside the BMP | saved with the `Z`, byte for byte |
| `txt-crlf` | ASCII TXT with CRLF | saved with the `Z`, CRLF kept |
| `txt-emoji` (Windows, macOS) | UTF-8 TXT with an emoji | refused with the open error dialog, file unchanged |
| `txt-emoji-linux` (Linux) | the TXT of `txt-emoji` | saved with the `Z`, byte for byte |
| `txt-html` | TXT holding HTML | opens as text; saved with the `Z`, byte for byte |
| `txt-lje` | UTF-8 TXT whose first character is U+0409 | saved with the `Z`, byte for byte |
| `txt-nul` | `hello world` and one NUL | refused with the open error dialog, file unchanged |
| `txt-utf16-bom-emoji` (Windows, macOS) | UTF-16 LE TXT with a BOM and an emoji | refused with the open error dialog, file unchanged |
| `txt-utf16-bom-emoji-linux` (Linux) | the TXT of `txt-utf16-bom-emoji` | saved with the `Z`, UTF-16 LE and BOM kept |
| `txt-utf16be-nobom` | UTF-16 BE TXT, no BOM, CRLF | saved with the `Z`, encoding, no BOM and CRLF kept |
| `txt-utf16le-nobom` | UTF-16 LE TXT, no BOM, CRLF | saved with the `Z`, encoding, no BOM and CRLF kept |
| `xlsx-cell-style-roundtrip` (Linux) | XLSX with a new cell style, a changed predefined one, a changed copy of a predefined one and an unchanged predefined one (`gen/mkxlsxstyles.py`) | after typing in A3, openpyxl reads the four styles with their fonts, borders and colours, number format and alignment, the cells keep their values and styles (`xlsx-model`); OOXML-Validator finds nothing new |
| `xlsx-cell-style-roundtrip-zip` (Windows, macOS) | the same XLSX | the same, by regexes on `styles.xml` |
| `xlsx-cell-style-border-side` (Linux, Windows) | the same XLSX | the left side of the style Totals gets a medium green line, and its cell keeps its other sides. Today: the editor cannot set one side of a cell style (`do-failed`) |
| `xlsx-cell-style-state` (Linux, Windows) | the same XLSX | the editor holds each cell style with its font, number format, fill and the border of each side with its style and colour |
| `xlsx-export-pdf` | the XLSX of `xlsx-save` | the text of the exported PDF has 1234.5 as `#,##0.00` shows it, with the separators of any locale |
| `xlsx-save` (Linux) | XLSX with a number, a formatted number and a date | after typing in A2, openpyxl reads row 1 with its values, format and date and the typed text in A2 (`xlsx-model`); OOXML-Validator finds nothing new |
| `xlsx-save-zip` (Windows, macOS) | the same XLSX | after typing in A2, row 1 keeps its values (regexes on the XML) |
| `xltx-open` | XLTX template with a number and a text | opens |

## Upgrade test

`upgrade.sh` (Linux), `win\upgrade.ps1` and `mac/upgrade.sh` install an
earlier version, leave user state with it, install the new package over it
without uninstalling, and check with the new version that the state is
still there.

```
./upgrade.sh --to new.deb --reset-state                      # from v0.18.6-alpha, downloaded
./upgrade.sh --from old.deb --to new.deb --reset-state \
    --rounds "keep lose-recent lose-recover lose-setting"
win\upgrade.ps1 -From old-setup.exe -To new-setup.exe -ResetState
mac/upgrade.sh --from old.dmg --to new.dmg --reset-state
```

| option | meaning |
|---|---|
| `--to FILE` | the new package: `.deb`, NSIS installer or `.dmg` |
| `--from FILE` | the package of the earlier version |
| `--from-release TAG` | without `--from`: the release to download it from, `v0.18.6-alpha` by default. `fetch_release.py` takes the asset of this system from the releases of the public repository and checks it against the sha256 digest the release gives for it |
| `--from-id ID`, `--to-id ID` | the identifiers of the two versions, `org.euro-office.lite` by default; `--to-id` is `--from-id` unless given. They name the folders the state is in |
| `--rounds "ROUND..."` | the rounds to run, `keep` by default (see below) |
| `--reset-state` | removes the state of both identifiers before each round. Without it the script stops (exit 2) when there is state |
| `--out DIR` | where the results go: `DIR/ROUND/upgrade.json` and the logs of the round |

On Windows the options are `-To`, `-From`, `-FromRelease`, `-FromId`,
`-ToId`, `-Rounds`, `-ResetState`, `-Out`, and `-ClearDesktop` as in run.ps1.
Exit status: 0 every check of every round went as expected, 1 some did not,
2 the test could not run: for instance, the earlier version did not leave
the state.

The test changes the recent files, the recovery folder and a setting of the
user it runs as. On a machine with a user, save them first with backup.sh
and put them back after with restore.sh; `--reset-state` is for a machine
that is thrown away after the run.

A round, in order:

1. The earlier version is installed. A settings file is written to its
   config folder, as the Settings panel writes it.
2. The earlier version opens `recent-a.docx` and `recent-b.docx` and is
   closed each time: two recent files.
3. It opens `killed.docx`, a word is typed, the round waits for the change
   in `recover/ID/changes/changes0.json` and kills the app: a third recent
   file and a document to recover.
4. The new package is installed over it.
5. The new version is started with no document. Its recent files are read
   once its start screen is up, before Recover, which opens a document and,
   on Windows and macOS, saves it with Save As: both add recent files.

The checks, each read from the log of the new version or from the disk:

| check | ok when |
|---|---|
| `binary-is-new` | the installed binary has the sha256 of the one in the new package, and not the one the earlier version had. The two packages can have the same version string. Windows reads the exe of the installer with `7z`; without it, the check is only that the exe changed |
| `started` | the new version, started with no document, gets a window. It is expected in every round. When it does not start, `recover-offered`, `recover-text`, `recent-kept`, `setting-kept` and `log-in-cache` are recorded as failed too |
| `recover-offered` | the log of the start with no document has `[RECOVER] candidates=N`, N at least 1 |
| `recover-text` | Recover is pressed and the typed word is back. Linux presses it through the page and asks the editor for its text (`start-click.js`, `word-text.js`). macOS presses it by its accessible name. Windows presses it through the page with `start-click.js` when the debugging channel answers (the workflow sets the policy with `cdp-check.ps1 -PolicyOnly`), and otherwise with ten Tab and a space (`Get-ButtonKeys`). Both then save the document as `recovered.docx` with Save As, as a recovered document is not saved over its file, and look for the word in that copy |
| `setting-kept` | Linux: the log of that start has `title bar mode=System source=setting`, which the app writes when it reads `title-bar.json`. Windows and macOS, where no start logs a setting: `default-folders.json` is in the config folder of `--to-id` with the bytes it was written with |
| `log-in-cache` | the log of that start is in the cache folder of the user, not in the temp folder: 0.18.6 moved the logs and the folders of the instances there |
| `recent-kept` | `recent-files.json` in the config folder of `--to-id` lists the three documents the earlier version opened, each by its own path (`recent_kept.py`, which compares the files themselves, so two spellings of one path match). It is read on the first start of the new version, before Recover: the log only counts the entries the editor gets, and opening a document adds it back, so a count does not show one lost entry |

No check reads a path with an identifier in it, except `recent-kept`, and
`setting-kept` on Windows and macOS, which take it from `--to-id`. The log of a start is
found by the pid in its name (`js-debug-<start>-<pid>.log`) under the cache
folder of the user and the temp folder, whatever folder the version keeps
it in. So a new version with another identifier that moves the state passes
with `--to-id` and nothing else changed, and one that leaves the state
behind fails `recent-kept`, `recover-offered`, `recover-text` or
`setting-kept`.

`--rounds` names the rounds, each a whole run from the earlier version.
`keep` is the test. `lose-recent`, `lose-recover` and `lose-setting` remove
`recent-files.json`, `recover/` or the settings file from the config folder
of `--from-id` between the two installs, as a migration that loses it
would. Such a round is ok only when the checks of that part fail and every
other check passes: it shows that the test sees the loss. `started` must
pass in every round: a new version that does not start fails the round even
where the checks of the lost part are expected to fail. In `upgrade.json`
each check has `ok` and `expected_ok`, and `verdict` is `ok` when they are
the same for every check.

```json
{
  "date": "2026-11-29T18:50:00+00:00",
  "from": "Euro-Office-Lite_0.18.5-alpha_amd64.deb",
  "from_binary_sha256": "...",
  "to": "Euro-Office-Lite_0.18.5-alpha_amd64.deb",
  "to_binary_sha256": "...",
  "from_id": "org.euro-office.lite",
  "to_id": "org.euro-office.lite",
  "lost": "recent",
  "verdict": "ok",
  "seconds": 79,
  "checks": [
    {"check": "recent-kept", "ok": false, "expected_ok": false,
     "detail": ".../recent-files.json: missing or not a list of recent files"}
  ]
}
```

In CI the jobs `upgrade-linux`, `upgrade-windows` and `upgrade-macos` run
the four rounds against the package of the build, once per architecture.
Each has `upgrade.json` of every round in the artifact
`upgrade-<system>-<arch>-result-<attempt>`, and, when it fails,
`upgrade-<system>-<arch>-diagnostics-<attempt>` with the logs of the rounds.

## result.json

```json
{
  "date": "2026-11-15T01:00:00+00:00",
  "mode": "normal",
  "package": "0.17.48-alpha",
  "binary_sha256": "...",
  "cases": [
    {"case": "txt-emoji", "ok": true, "expected": "rejected-with-dialog",
     "observed": "rejected-with-dialog", "detail": "log: ...; dialog: '...'",
     "screenshot": null, "seconds": 14}
  ]
}
```

`screenshot` is the screenshot path relative to the folder of `result.json`,
or `null`. A skipped case also has `"skipped": true`.

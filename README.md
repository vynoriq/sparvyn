# Sparvyn Pro

**An all-in-one PC speed and care toolkit for Windows 10 and 11, written in Rust.**
Measure your PC, fix what slows it down, then measure again: the before/after comparison is the proof.
Every change is explained in plain words, saved with its old value, and can be undone with one click.

![Speed score](docs/screens/score.png)

## Why another optimizer?

Most "PC cleaners" promise speed and show a big number. Sparvyn Pro does three things differently:

1. **Proof, not promises.** The Speed score measures start-up time, RAM and processor use at rest, running
   processes, startup programs, free space and junk. Measure before, apply fixes, measure after, and save a
   proof report.
2. **Everything is reversible.** Each change is written to an undo journal with the exact old value before it
   is applied. If one step fails, the steps already applied are rolled back. A Windows restore point is made
   before big changes when you run as administrator.
3. **One small native app.** One Rust program, no runtime, no background service, no telemetry, no account.
   It works offline and sends nothing anywhere.
4. **Completely free.** Every feature is free for everyone. There is no paid edition, no licence key and no
   upsell inside the app.

## Features

| Area | What it does |
|---|---|
| **Speed score** | Measures the PC, explains what costs points, compares any two measurements and saves an HTML proof report. |
| **Live PC** | A real 3D view of the PC, drawn on the graphics card: case, motherboard, cooler, memory sticks, graphics card, fans, cables and the back panel. It moves with live readings: each processor thread lights up, fans turn (the graphics card's at its measured speed), air flows through the case and warms with load. Turn it all the way round and zoom in. Show mode puts a bigger processor, card or memory in the picture just for fun; the real parts are always listed below it. |
| **Startup** | Registry Run keys, Startup folders, scheduled tasks and auto-start services, with an impact estimate. Turns items off the same way Task Manager does (nothing is deleted). Services can be delayed instead of stopped. |
| **Cleaner** | Temp files, Windows Update leftovers, Delivery Optimization cache, error reports, crash dumps, old setup logs, shader caches, app caches, thumbnail cache, Recycle Bin. Only files older than a safe age; files in use are skipped. Browser caches only with your consent, and never cookies, passwords or history. |
| **Disk space** | Multi-threaded scan of a drive or folder, shown as a two-level treemap with a sorted list. Cloud-only OneDrive files count as zero. Move items to the Recycle Bin with protection for system folders. |
| **Uninstaller** | Runs the program's own uninstaller, waits for it, then finds leftover folders and registry keys with strict name matching. Folders go to the Recycle Bin, registry keys are backed up to a `.reg` file first. |
| **Task manager** | Processor, memory, disk and **GPU** use per program (from the same counters Task Manager uses), grouped or per process, parent process, listening ports, internet connections, and "end task tree". Parts of Windows are protected. |
| **RAM & Game mode** | Free up RAM (working-set trim, plus standby-list purge as administrator) with a before/after number. Game / Focus mode switches the power plan, turns on Windows Game Mode, pauses chosen background apps and frees RAM, and one click puts it all back. |
| **Heavy apps** | Profiles for AutoCAD, Revit, 3ds Max, SketchUp, Primavera P6, Photoshop, Illustrator, Premiere Pro, After Effects, DaVinci Resolve, Blender, Visual Studio, Android Studio, Unreal and Unity, any installed Vynoriq app, and any .exe you add. A boost frees RAM, switches to High performance, runs the program on the strongest graphics card, gives it above-normal priority and pauses sync and chat apps (never the program's own helpers). While it runs you see live processor, memory, graphics, video-memory and disk use, with a plain sentence on what is slowing it down. Everything is put back by itself when the program closes, or when this app closes. It can also start a boost by itself when you open the program. Before you start, it checks memory, video memory, the page file and free space on C:. |
| **Privacy & debloat** | 20 tweaks in four groups (privacy, ads and suggestions, performance, gaming), each with a plain explanation and its own on/off switch. Removal of unwanted built-in Store apps, which the Store can reinstall. |
| **Safety check** | Defender status, threats and exclusions; programs using Windows names from the wrong folder; remote-control tools and miners; Remote Desktop and Remote Assistance; firewall; UAC; unknown internet connections; open ports; odd startup entries and scheduled tasks; accounts. |
| **Hardware & updates** | Processor, graphics card (temperature, use, video memory, power, fan), each memory stick, motherboard, Wi-Fi, Bluetooth and sound at once. Disk health, temperature, wear and power-on hours; graphics card temperature and use; RAM sticks and their speed (with an XMP hint); devices with driver problems; driver dates; pending restarts; a Windows Update check. |
| **File search** | As administrator, reads the NTFS file table of every fixed drive in seconds and finds files while you type. Filters for folders, documents, pictures, videos, music, archives and programs. |
| **Undo center** | Every change with its old and new value. Undo any one of them, make a restore point, or open System Restore. |

Light and dark themes follow Windows. **Practice mode** (`--practice`, or in Settings) shows exactly what
each action would change without changing anything.

## Screenshots

| | |
|---|---|
| ![Startup](docs/screens/startup.png) | ![Cleaner](docs/screens/cleaner.png) |
| ![Disk space](docs/screens/disk.png) | ![Task manager](docs/screens/tasks.png) |
| ![Privacy](docs/screens/tweaks.png) | ![Safety check](docs/screens/health.png) |
| ![Heavy apps](docs/screens/heavy.png) | ![RAM & Game mode](docs/screens/boost.png) |

## Install

Download `sparvyn.exe` from [Releases](../../releases) and run it. Some features (services, system-wide tweaks,
restore points, Windows' own temp folders and instant search of all drives) need administrator rights; the
app offers "Restart as administrator" when they are needed.

## Build from source

Rust stable with the MSVC toolchain on Windows:

```powershell
cargo build --release
.\target\release\sparvyn.exe
```

Command-line options: `--practice` (change nothing), `--dark` / `--light`, `--page <name>`
(`score`, `startup`, `cleaner`, `disk`, `uninstall`, `tasks`, `boost`, `tweaks`, `health`, `hardware`, `search`, `undo`, `settings`).

## How changes are made safe

- Registry changes store the value's raw bytes and type, so undo writes back exactly what was there, or removes
  a value that did not exist before.
- Startup items are switched with the `StartupApproved` keys Windows itself uses.
- Services are set to *Manual* or *Delayed*, never deleted or disabled.
- Deleted folders go to the Recycle Bin; deleted registry keys are exported with `reg export` first.
- Built-in apps are removed only for the current user.
- The undo journal and settings live in `%LOCALAPPDATA%\Vynoriq\Sparvyn`.

## Licence

Dual-licensed under [MIT](LICENSE-MIT) or [Apache-2.0](LICENSE-APACHE), at your option.

Made by [Vynoriq](https://vynoriq.com).

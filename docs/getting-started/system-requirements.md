# System requirements

> **Pre-release:** these are qualification *targets*. They become support claims only after M0/M4 tests pass on **named physical** hardware and packages. The assumed/simulated profiles below are planning placeholders. A VM, CI runner, or development Mac is not physical qualification evidence.

## Experimental preview scope

The initial SQLite alpha targets macOS on Apple Silicon. Its notes will list the configurations actually exercised and any limitations. The baseline below guides future performance work. A test on a recent Mac cannot establish support or performance on an older machine.

## Baseline qualification machine

- 64-bit, two-core CPU around 1.6 GHz or better (a low-end officially Windows-11-supported quad-core is an acceptable recorded substitute).
- 4 GiB RAM on Windows and Linux. A still-patched Intel Mac at this floor is not realistically available; the assumed Intel Mac profile is 8 GiB and is **not** the 4 GiB claim.
- 2 GiB free disk for the app, local state, and temporary export headroom.
- 1024×768 display; core flows must remain usable at 1024×700 effective pixels.
- SSD or HDD-class storage represented in launch benchmarks.

## Assumed / simulated profiles (planning only)

The classes below are planning placeholders. They do **not** close M0-11 and must not appear in a support matrix. A development Mac, VM, or CI runner is not the low-spec profile.

| Assumed class | Assumed OS image | Role |
|---|---|---|
| 2018–2019 x64 business laptop, officially Windows-11-supported CPU, **4 GiB RAM**, 1366×768, integrated graphics, SSD | Windows 11 current GA x64 + Evergreen WebView2 | Budget + WebView2 |
| Same class; 5400 RPM disk or USB 2.0 HDD as the install/data volume | Same Windows image | HDD launch sample |
| Second x64 laptop, 4–8 GiB | Ubuntu 24.04 LTS desktop amd64, stock WebKitGTK | `.deb` / AppImage / WebKit |
| 2019–2020 Intel Mac, **8 GiB** (RAM exception vs the 4 GiB floor) | A currently security-maintained macOS (Sonoma 14 or Tahoe 26, not 12/13) | Intel DMG |
| Existing Apple Silicon development Mac | Current maintained macOS | Apple Silicon package smoke only, never the low-spec profile |

When a physical box is later named, replace the placeholder row with the real model, RAM, disk, OS build, and WebView/WebKit version. Until then every budget number stays a target, not a measured claim.

## Proposed operating-system tiers

| Tier | Proposed coverage |
|---|---|
| Supported/tested | Windows 11 x64; named maintained Linux x64 distributions; currently security-maintained macOS on Intel and Apple Silicon. |
| Compatibility-tested | Windows 10 x64 only as a separately qualified ESU/LTSC cell, not general support; older maintained Linux/macOS configurations where a monthly smoke test remains green. |
| Unsupported | 32-bit systems, Windows 7/8, unsupported system WebViews/WebKit, and systems below 4 GiB RAM. |

Old hardware is a core target. Unsupported, unpatched operating systems are not: a database client handles credentials and production data, so the project will not imply security support that the OS vendor no longer provides.

## Windows WebView2 and offline installation

Tauri uses Microsoft Edge WebView2. Normal Windows 10/11 systems usually have it. 900DB plans to publish a small normal installer and a separately identified offline-runtime package for air-gapped systems. The offline package is materially larger; release pages must show the full download size before a user starts.

## Linux WebKitGTK

Linux packages use the distribution WebKitGTK runtime. A package is supported only after install and launch smoke tests on the named distribution. An AppImage alone does not prove WebKit compatibility.

See `COMPATIBILITY.md` in the repository root (outside this offline documentation tree) and the [performance budget](../development/performance-budget.md).


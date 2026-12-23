<p align="center"><img src="assets/logo.png" width="112" alt="The logo of GCC LITE: a fan inside a ring of coloured light"></p>

<h1 align="center">GCC LITE</h1>

<p align="center">
  Fans, lighting, temperatures, drives, memory, WiFi and updates for GIGABYTE motherboards.<br>
  One program of 1.1 MB, without a kernel driver.
</p>

<p align="center">
  <a href="https://github.com/mertrusen/GCC-LITE/actions/workflows/ci.yml"><img src="https://github.com/mertrusen/GCC-LITE/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <img src="https://img.shields.io/badge/Windows-64--bit-0a7bbb" alt="64-bit Windows">
  <img src="https://img.shields.io/badge/Rust-1.88%2B-b7410e" alt="Rust 1.88 or newer">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-2ea043" alt="MIT license"></a>
</p>

<p align="center"><b>English</b> · <a href="README.tr.md">Türkçe</a></p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/en/system-light.png">
    <img src="docs/en/system-dark.png" alt="The System page with load and temperature of the processor, graphics card, memory and SSD">
  </picture>
  <br>
  <sub>The System page: load, temperature and the last minute of the processor, graphics card, memory and SSD, live.</sub>
</p>

GCC LITE does the everyday jobs of GIGABYTE Control Center in a single small program written in Rust. It is an independent project and is not affiliated with GIGABYTE.

| | GIGABYTE Control Center | GCC LITE |
| --- | --- | --- |
| On disk | 603 MB, 656 files | 1.1 MB, 1 file |
| Memory in the background | 30 MB (its fan service alone) | 2.4 MB (in the tray) |
| Access to the hardware | its own kernel driver | the interface in the BIOS, no driver |

<sub>Measured on one PC with Windows 11: GCC 26.11.17.01 and a test build of GCC LITE 0.9.0. In the tray GCC LITE used no measurable processor time.</sub>

## What it does

<table>
<tr>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/home-light.png"><img src="docs/en/home-dark.png" alt="Home page with temperatures, fans, profiles and voltages"></picture>

### Home

- Temperatures, fan speeds and voltages of the board on one page.
- Switch the profile of all fans with one click.
- New versions, health of the drives and memory in short.

</td>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/fans-light.png"><img src="docs/en/fans-dark.png" alt="Fans page with a fan curve"></picture>

### Fans

- A curve with seven points for every fan. The chip on the board runs it, so it keeps working when the program is closed.
- Save sets of curves as profiles and switch between them from the tray.
- Stop a case fan while it is cool.
- **Find this fan** speeds one up for 15 seconds, so you can see which it is.
- **Restore original** puts the old settings of the chip back.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/lighting-light.png"><img src="docs/en/lighting-dark.png" alt="Lighting page with effects and a color picker"></picture>

### Lighting

- Static, breathing, flashing, double flash, color cycle, random and wave.
- Lights on the board, 12 V strips and ARGB headers, together or one by one.
- The controller on the board plays the effects. Nothing has to run in the background.

</td>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/updates-light.png"><img src="docs/en/updates-dark.png" alt="Updates page with the installed and the published BIOS version"></picture>

### Updates

- Compares BIOS and drivers with GIGABYTE's own update list.
- Also looks for a newer BIOS on GIGABYTE's download server, because the list can trail by weeks.
- When it cannot tell for certain, it says so instead of guessing.
- Links open in your browser. The program never downloads or installs anything itself.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/drives-light.png"><img src="docs/en/drives-dark.png" alt="Drives page with health and SMART records"></picture>

### Drives

- Health, remaining life, temperature and SMART records of NVMe and SATA drives.
- Tells you when a drive reports a problem.
- Only reads; nothing is written to the drives.

</td>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/memory-light.png"><img src="docs/en/memory-dark.png" alt="Memory page with the modules and the programs that use the most"></picture>

### Memory

- The module in every slot with its speed and voltage.
- The programs that use the most memory.
- A hint when the memory runs in one channel, or slower than it could.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/latency-light.png"><img src="docs/en/latency-dark.png" alt="WiFi latency test with one line for the router and one for the internet"></picture>

### WiFi latency

- Shows whether lag comes from the WiFi or from the internet.
- The gaming mode keeps the adapter from looking for other networks while you play.

</td>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/compass-light.png"><img src="docs/en/compass-dark.png" alt="WiFi compass with the signal in four directions"></picture>

### WiFi compass

- Measures the signal while you turn the antenna, and names the best direction.
- Network, channel, link speed and a live graph of the signal.

</td>
</tr>
</table>

It speaks English and Turkish and has a light and a dark theme.

Overclocking and the lights on memory modules are not included.

## Supported boards

**So far it has only been tested on one real board, the X870 AORUS ELITE WIFI7 ICE.** All others have been tested with simulated hardware. If you try it on yours, please [tell how it went](https://github.com/mertrusen/GCC-LITE/issues/new?template=board.yml).

| Page | What it needs |
| --- | --- |
| Fans, temperatures, voltages | An ITE IT8686E, IT8688E, IT8689E, IT8696E or IT8698E chip, and GIGABYTE's hardware interface in the BIOS. Further headers on an IT8791E or IT87952E are supported too. |
| Lighting | An ITE light controller connected over USB (`048D:5711`, `5702`, `5701`, `8297` or `8950`) |
| Updates | A board in GIGABYTE's update list |
| System, Drives, Memory, WiFi | Any PC with 64-bit Windows |

<details>
<summary><b>Does the BIOS of my board have the interface?</b></summary>

<br>

These boards were looked up in a [public collection of ACPI tables](https://github.com/linuxhw/ACPI). This only shows what their BIOS offers; GCC LITE has not been tried on them.

| Interface | Boards |
| --- | --- |
| Complete | B650M GAMING X AX, Z790 AORUS PRO X, Z790 UD AX |
| Complete with a recent BIOS | B550 AORUS ELITE AX V2, B550 AORUS PRO V2, B550I AORUS PRO AX, B550M AORUS PRO-P, B550M S2H, X570 AORUS MASTER, X470 AORUS GAMING 5 WIFI, B450 AORUS ELITE V2, B450 AORUS PRO WIFI |
| Only a part, so fans may not work | B550 VISION D, X570 AORUS PRO, B450 AORUS ELITE, B450M DS3H, A320M-S2H, AX370-Gaming K5, Z390 I AORUS PRO WIFI, Z390 UD, Z370M DS3H, H410M S2H, X299 UD4 |
| Missing | H270-HD3, Z270N-WIFI, Z170X-Gaming 5 |

</details>

On a board it does not know, the names of fans, temperatures and lights are guesses, and the program says so. Boards whose lights are driven by the fan chip, for example the H610M S2H, are not supported on the Lighting page. The hardware of other brands is never touched.

## Download

> [!IMPORTANT]
> **There is no ready-made download yet.** Antivirus software often blocks new programs without a paid signature by mistake, and this has happened to test builds of GCC LITE too. The files will be published here once that has been sorted out with the antivirus vendor. Until then you can [build it yourself](#building).

There will be two files:

- **`GCC-LITE-Setup.exe`** installs the program, adds it to the Start menu and starts it in the tray with Windows. It can also switch off the fan service of GCC, so that two programs do not control the same fans.
- **`GCC-LITE-Portable.exe`** runs from any folder without installing.

Tested on Windows 11; Windows 10 is expected to work. Fans, and the temperatures of the processor and the memory, need administrator rights. The installed program gets them when Windows starts; the portable one has a button for it. Everything else works without.

To remove the program, use **Settings → Apps** in Windows. The fans get the settings back they had before.

The files are built on GitHub's servers from the source in this repository. This command proves it for a downloaded file:

```powershell
gh attestation verify GCC-LITE-Setup.exe --repo mertrusen/GCC-LITE
```

They are not signed, so Windows SmartScreen may ask before it opens them for the first time. If your antivirus program blocks a file, leave the protection on and report the false alarm to its vendor.

## Safety

- A fan curve always ends at 100%. The CPU fan cannot be set below 20%, a pump not below 60%, not even by editing the settings file.
- Every value written to a chip is read back. If one does not match, the old settings are restored.
- The original settings of the fans are saved before the first change.
- Only the registers of the fan chips can be written. Drives and memory modules are only read.
- The copy that starts with Windows is in `Program Files`, where programs without administrator rights cannot change it.

It still changes settings of your hardware, and you use it at your own risk.

## Privacy

There is no account, and no usage data is collected. The program connects to:

| Address | What for | When |
| --- | --- | --- |
| `mb.download.gigabyte.com` | Lists of BIOS versions and drivers | Once a day, or when you press **Check now** |
| `api.github.com` | Whether there is a new version of GCC LITE | Together with the check above |
| Your router and `1.1.1.1` | Pings of the latency test | Only while the test runs |

The daily check can be switched off in the settings.

## How it works

GIGABYTE's BIOS offers functions that read and write the fan chip, and Windows comes with a driver that can call them (ACPI-WMI). GCC LITE uses these functions, so it does not have to install a kernel driver. It takes the same locks as GCC and common monitoring programs, so that two programs do not touch a chip at the same moment.

Fan curves are stored in the fan chip and light effects in the light controller. Both keep working when the program is closed.

## Building

You need [Rust](https://rustup.rs) 1.88 or newer. With the GNU toolchain, neither Visual Studio nor the Windows SDK is required:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
```

```powershell
cargo +stable-x86_64-pc-windows-gnu build --release
```

The program is then in `target\release\gcc-lite.exe`. Your own build is a new, unsigned program as well, so antivirus software may react to it.

`cargo test` runs the tests. They use simulated chips and never touch your hardware. On GitHub's servers every change is also scanned with Microsoft Defender, and [a script](tools/try-setup.ps1) installs the program, opens every page, updates it and removes it again.

| Folder | Contents |
| --- | --- |
| `src/hw` | BIOS interface, fan chips, light controllers, memory modules |
| `src/net` | Update checks, WiFi |
| `src/ui` | Drawing, pages, window, tray and setup |

The only dependency is Microsoft's [windows-sys](https://crates.io/crates/windows-sys).

## License

[MIT](LICENSE)

GCC LITE is not affiliated with, endorsed by or supported by GIGABYTE. GIGABYTE, AORUS and GIGABYTE Control Center are names and trademarks of GIGA-BYTE Technology Co., Ltd. This repository contains no code, pictures or files from GIGABYTE.

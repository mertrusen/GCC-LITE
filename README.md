<p align="center">
  <a href="https://github.com/mertrusen/GCC-LITE/releases/latest"><img src="docs/banner.png" alt="GCC LITE: fans, lighting, temperatures, drives, network and updates for GIGABYTE motherboards in one small program"></a>
</p>

<h1 align="center">GCC LITE</h1>

<p align="center">
  A lightweight alternative to GIGABYTE Control Center for GIGABYTE and AORUS motherboards:<br>
  fans, RGB lighting, temperatures, drives, memory, network and updates in 1.5 MB, without a kernel driver.
</p>

<p align="center">
  <a href="https://github.com/mertrusen/GCC-LITE/releases/latest/download/GCC-LITE-Setup.exe"><img src="https://img.shields.io/badge/Download_for_Windows-0f766e?style=for-the-badge" height="40" alt="Download for Windows"></a>
  <br>
  <sub>Free, for 64-bit Windows. No installation wanted? Take the <a href="https://github.com/mertrusen/GCC-LITE/releases/latest/download/GCC-LITE-Portable.exe">portable version</a></sub>
</p>

<p align="center">
  <a href="https://github.com/mertrusen/GCC-LITE/actions/workflows/ci.yml"><img src="https://github.com/mertrusen/GCC-LITE/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI"></a>
  <a href="https://github.com/mertrusen/GCC-LITE/releases/latest"><img src="https://img.shields.io/github/v/release/mertrusen/GCC-LITE?color=2dd4bf" alt="Latest release"></a>
  <img src="https://img.shields.io/badge/Windows-64--bit-0a7bbb" alt="64-bit Windows">
  <img src="https://img.shields.io/badge/Rust-1.88%2B-b7410e" alt="Rust 1.88 or newer">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-2ea043" alt="MIT license"></a>
</p>

<p align="center">
  <a href="#what-it-does">Features</a> · <a href="#compared-with-gigabyte-control-center">Comparison</a> · <a href="#supported-boards">Supported boards</a> · <a href="README.tr.md">Türkçe</a>
</p>

<p align="center">
  <picture>
    <source media="(prefers-color-scheme: light)" srcset="docs/en/system-light.png">
    <img src="docs/en/system-dark.png" alt="The System page with load and temperature of the processor, graphics card, memory and SSD">
  </picture>
  <br>
  <sub>The System page: load, temperature and the last minute of the processor, graphics card, memory and SSD, live.</sub>
</p>

GCC LITE does the everyday jobs of GIGABYTE Control Center in a single small program written in Rust. It is an independent project and is not affiliated with GIGABYTE.

## Compared with GIGABYTE Control Center

| | GIGABYTE Control Center | GCC LITE |
| --- | ---: | ---: |
| Size on disk | 603 MB, 656 files | **1.5 MB, 1 file** |
| Start until the window can be used | 4.0 to 4.3 s | **0.05 s** |
| Processor time for the start | 4.3 to 4.7 s | **0.2 to 0.4 s** |
| Memory, home page | 148 to 157 MB | **4 MB** |
| Memory, lighting page | 179 MB | **6 MB** |
| Memory, updates page | 168 MB | **6 MB** |
| Memory, WiFi page | 225 MB | **6 MB** |
| Memory in the background | 45 MB | **2 MB** |
| Access to the hardware | its own kernel driver | the interface in the BIOS |
| Installs drivers and BIOS by itself | yes | no, it links to GIGABYTE's download |
| Overclocking, lights on memory modules | yes | no |

<sub>Measured on one PC (Ryzen 7 9700X, Windows 11), so other PCs will give other numbers. GCC 26.11.17.01 against GCC LITE 1.0.0. Memory is the private working set, the number Task Manager shows. For GCC it is <code>GCC.exe</code> alone; in the background its fan service is included. 260 MB of GCC's size are installers it has downloaded.</sub>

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
- Changes are saved right away in a profile of their own, and **Undo** takes them back. The default profile always stays as it is.
- Stop a case fan while it is cool.
- **Find this fan** speeds one up for 15 seconds, so you can see which it is.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/lighting-light.png"><img src="docs/en/lighting-dark.png" alt="Lighting page with zones, effects and a color picker"></picture>

### Lighting

- Static, breathing, color cycle, wave, and a color that follows the temperature.
- All zones together, some of them as a group, or each on its own.
- The controller on the board plays most effects by itself. Wave and temperature need the program running, in the tray is enough.

</td>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/history-light.png"><img src="docs/en/history-dark.png" alt="History of load, temperature and power as graphs"></picture>

### History

- Load, temperature and power of the processor, graphics card, memory and SSD over the last minute, ten minutes or hour.
- Point at the graph to read the values of that second.
- Can go on recording while the window is closed.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/checkup-light.png"><img src="docs/en/checkup-dark.png" alt="Checkup page with problems and buttons that solve them"></picture>

### Checkup

- Finds what is wrong and says what to do: another program that fights over the lights, memory below its rated speed, hot parts, failing drives, sudden power losses.
- Many of them are solved with one button.

</td>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/updates-light.png"><img src="docs/en/updates-dark.png" alt="Updates page with the installed and the published BIOS version"></picture>

### Updates

- Compares BIOS and drivers with GIGABYTE's own update list.
- Also looks for a newer BIOS on GIGABYTE's download server, because the list can trail by weeks.
- When it cannot tell for certain, it says so instead of guessing.
- BIOS and drivers open in your browser. The program never installs them itself.
- Installs new versions of GCC LITE with one click and keeps your settings.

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
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/processor-light.png"><img src="docs/en/processor-dark.png" alt="Processor page with every core, the busiest programs and the specifications"></picture>

### Processor and memory

- Every core live, the programs that work the most, and what the processor is.
- The memory module in every slot, with a hint when it runs slower than it could.

</td>
</tr>
</table>

### Network

<table>
<tr>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/radar-light.png"><img src="docs/en/radar-dark.png" alt="WiFi radar with the networks around"></picture>

### Radar and channels

- All networks around you at a glance, and the channel with the least traffic.

</td>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/speed-light.png"><img src="docs/en/speed-dark.png" alt="Speed test with download, upload and a graph"></picture>

### Speed test

- Measures download and upload, and says whether the WiFi, the cable or your internet plan is the limit.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/devices-light.png"><img src="docs/en/devices-dark.png" alt="List of the devices on the network"></picture>

### Devices

- What is connected to your router right now, with the name, model or maker. If you like, it tells you when a new device joins.

</td>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/guest-light.png"><img src="docs/en/guest-dark.png" alt="QR code that lets a guest into the WiFi"></picture>

### Guest code

- Guests point their phone camera at a QR code and are connected. Nobody has to type the password.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/latency-light.png"><img src="docs/en/latency-dark.png" alt="Latency test with one line for the router and one for the internet"></picture>

### Latency

- Shows whether lag comes from the WiFi or from the internet.
- The gaming mode keeps the adapter from looking for other networks while you play.

</td>
<td width="50%" valign="top">
<picture><source media="(prefers-color-scheme: light)" srcset="docs/en/compass-light.png"><img src="docs/en/compass-dark.png" alt="WiFi compass with the signal in four directions"></picture>

### Compass

- Measures the signal while you turn the antenna, and names the best direction.

</td>
</tr>
</table>

There is more: a log of lost WiFi connections with the reason, a repair that reconnects when the WiFi is stuck, and a page for network cables that finds slow links and bad ports.

It speaks English, Chinese, Russian, Spanish, Portuguese, German and Turkish, and has a light and a dark theme. The icon next to the clock can show the logo or the processor temperature, or be hidden completely.

Overclocking and the lights on memory modules are not included.

## Supported boards

Look for the start of your board's name. `B650` also means B650M and B650I, `B850` also B850M, and so on.

| | Series | Fans | Lighting | Updates |
| --- | --- | :---: | :---: | :---: |
| **AMD AM5** | X870E, X870, B850, B840 | ✅ | ✅ | ✅ |
|  | X670E, X670, B650E, B650, A620 | ✅ | ✅ | ✅ |
| **AMD AM4** | X570S, X570, B550, A520 | ⚠️ | ✅ | ⚠️ |
|  | X470, B450, X370, B350, A320 | ⚠️ | ⚠️ | ⚠️ |
| **Intel LGA1851** | Z890, B860, W880 | ✅ | ✅ | ✅ |
|  | H810, Q870 | ✅ | ⚠️ | ✅ |
| **Intel LGA1700** | Z790, B760 | ✅ | ✅ | ✅ |
|  | Z690, B660 | ✅ | ✅ | ⚠️ |
|  | H610 | ⚠️ | ⚠️ | ⚠️ |
| **Intel LGA1200** | Z590, H570, B560, Z490, H470, B460 | ⚠️ | ✅ | ⚠️ |
|  | H510, H410 | ⚠️ | ⚠️ | ⚠️ |
| **Intel LGA1151** | Z390, B365 | ⚠️ | ✅ | ⚠️ |
|  | Z370, H370, B360, H310 | ⚠️ | ⚠️ | ⚠️ |
| **Workstation** | TRX50, WRX90, W790, X299 | ⚠️ | ✅ | ⚠️ |
| **Older** | Z270, H270, Z170 | ❌ | ❌ | ⚠️ |

✅ expected to work · ⚠️ depends on the model or its BIOS version · ❌ does not work

**Tested on a real board so far: X870 AORUS ELITE WIFI7 ICE.** The rest of the table comes from what is known about the chips and the BIOS of each series. If you try it on yours, please [tell how it went](https://github.com/mertrusen/GCC-LITE/issues/new?template=board.yml).

- The pages System, Drives, Memory and Network work on any PC with 64-bit Windows.
- With ⚠️ for fans, install the newest BIOS first: some AM4 boards only got the needed interface with an update.
- Some B760, B860, Z890, H610, H810 and Q870 boards drive part of their lights with the fan chip. GCC LITE cannot set those lights.
- On a board it does not know, the names of fans, temperatures and lights are guesses, and the program says so. The hardware of other brands is never touched.

<details>
<summary><b>Chips, and boards whose BIOS has been looked at</b></summary>

<br>

| Page | What it needs |
| --- | --- |
| Fans, temperatures, voltages | An ITE IT8686E, IT8688E, IT8689E, IT8696E or IT8698E chip, and GIGABYTE's hardware interface in the BIOS. Further headers on an IT8791E or IT87952E are supported too. |
| Lighting | An ITE light controller connected over USB (`048D:5711`, `5702`, `5701`, `8297` or `8950`) |
| Updates | A board in GIGABYTE's update list |
| System, Drives, Memory, Network | Any PC with 64-bit Windows |

These boards were looked up in a [public collection of ACPI tables](https://github.com/linuxhw/ACPI). This only shows what their BIOS offers; GCC LITE has not been tried on them.

| Interface | Boards |
| --- | --- |
| Complete | B650M GAMING X AX, Z790 AORUS PRO X, Z790 UD AX |
| Complete with a recent BIOS | B550 AORUS ELITE AX V2, B550 AORUS PRO V2, B550I AORUS PRO AX, B550M AORUS PRO-P, B550M S2H, X570 AORUS MASTER, X470 AORUS GAMING 5 WIFI, B450 AORUS ELITE V2, B450 AORUS PRO WIFI |
| Only a part, so fans may not work | B550 VISION D, X570 AORUS PRO, B450 AORUS ELITE, B450M DS3H, A320M-S2H, AX370-Gaming K5, Z390 I AORUS PRO WIFI, Z390 UD, Z370M DS3H, H410M S2H, X299 UD4 |
| Missing | H270-HD3, Z270N-WIFI, Z170X-Gaming 5 |

</details>

## Download

Get the newest version from the [release page](https://github.com/mertrusen/GCC-LITE/releases/latest):

- **`GCC-LITE-Setup.exe`** installs the program, adds it to the Start menu and starts it in the tray with Windows. It also switches off the fan service of GCC, so that two programs do not control the same fans.
- **`GCC-LITE-Portable.exe`** runs from any folder without installing.

> [!NOTE]
> The files are not signed, because a signature costs money every year. Windows SmartScreen may ask before it opens them for the first time, and antivirus programs sometimes block new, unsigned programs by mistake. This happened to test builds of GCC LITE too. If it happens to you, leave the protection on, report the false alarm to the vendor, or [build it yourself](#building).

Tested on Windows 11; Windows 10 is expected to work. Fans, and the temperatures of the processor and the memory, need administrator rights. The installed program gets them when Windows starts; the portable one has a button for it. Everything else works without.

**New versions** come from this page. The program tells you about them, and **Updates → Update** downloads the new setup from GitHub, checks it against the SHA-256 published there and installs it over the old version. The portable copy opens the release page instead.

To remove the program, use **Settings → Apps** in Windows. The fans get the settings back they had before.

The files are built on GitHub's servers from the source in this repository. This command proves it for a downloaded file:

```powershell
gh attestation verify GCC-LITE-Setup.exe --repo mertrusen/GCC-LITE
```

## Questions

**Is there one program that replaces GIGABYTE Control Center for both fans and RGB?**
That is what GCC LITE is for. It sets the fan curves and the lighting of GIGABYTE and AORUS desktop boards in one program, and it checks for new BIOS versions and drivers.

**How is it different from OpenRGB and Fan Control?**
OpenRGB controls the lights and Fan Control the fans of many brands. GCC LITE is only for GIGABYTE boards, but does both. If you also have lights on the memory, the graphics card or devices of other brands, OpenRGB is the better choice for those.

**Do I need GIGABYTE Control Center or RGB Fusion for it?**
No, it uses no part of them. If one of them stays installed, do not let both run at the same time, or they fight over the lights. The Checkup page finds this and can close GCC.

**Does it work on GIGABYTE and AORUS laptops?**
Not for fans and lights. It is made for desktop motherboards.

**Is it free?**
Yes, free and open source under the MIT license, without ads or an account.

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
| `github.com` | The new version of GCC LITE | Only when you press **Update** |
| Your router and `1.1.1.1` | Pings | While the latency test is open, and for the repair of a stuck WiFi if you switch it on |
| Devices in your home network | The list of devices and their names | While that page is open, and every five minutes if you switch on the alert for new devices |
| `speed.cloudflare.com` | The speed test, up to 2 GB | Only when you start it |

The daily check can be switched off in the settings. The password for the guest code comes from Windows and is only drawn on your screen; it is not saved or sent.

## How it works

GIGABYTE's BIOS offers functions that read and write the fan chip, and Windows comes with a driver that can call them (ACPI-WMI). GCC LITE uses these functions, so it does not have to install a kernel driver. It takes the same locks as GCC and common monitoring programs, so that two programs do not touch a chip at the same moment.

Fan curves are stored in the fan chip and most light effects in the light controller. They keep working when the program is closed.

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
| `src/net` | Update checks, WiFi, cable, devices, speed test |
| `src/ui` | Drawing, pages, window, tray and setup |

The only dependency is Microsoft's [windows-sys](https://crates.io/crates/windows-sys).

## License

GCC LITE is free and open source under the [MIT License](LICENSE): everybody may use, change and share it. The finished program also contains parts of the Rust standard library, windows-sys and mingw-w64; their notices are in [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) and come with every copy.

GCC LITE is not affiliated with, endorsed by or supported by GIGABYTE. GIGABYTE, AORUS and GIGABYTE Control Center are names and trademarks of GIGA-BYTE Technology Co., Ltd. This repository contains no code or pictures from GIGABYTE. The tables of fan headers and light zones in `src/hw` hold facts that were taken from the board lists of GIGABYTE Control Center.

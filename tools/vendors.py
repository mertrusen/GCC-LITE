"""Makes src/net/vendors.bin: which maker a hardware address belongs to.

Usage: python tools/vendors.py [oui.csv]

Reads the public list of the IEEE and keeps the makers that are common in homes.
For each maker the file holds: length of the name, name, number of prefixes (two
bytes, low one first), and the prefixes with three bytes each, sorted.
"""

import csv
import io
import re
import sys
import urllib.request
from pathlib import Path

SOURCE = "https://standards-oui.ieee.org/oui/oui.csv"

# The name to show, and what the name in the list starts with
MAKERS = {
    "Acer": "acer ", "Amazon": "amazon", "Anker": "anker|fantasia trading", "Apple": "apple,", "Aqara": "lumi united",
    "Arçelik": "ar.elik", "Arlo": "arlo tech", "Arris": "arris|commscope", "ASRock": "asrock",
    "ASUS": "asustek", "AVM (FRITZ!)": "avm ", "Axis": "axis comm", "AzureWave": "azurewave",
    "Bang & Olufsen": "bang & olufsen", "Beken": "beken", "Belkin": "belkin", "Bosch / Siemens": "bsh hausger|robert bosch",
    "Bose": "bose corp", "Bouffalo Lab": "bouffalo", "Broadcom": "broadcom", "Brother": "brother ind",
    "Canon": "canon ", "Chicony": "chicony", "Cisco": "cisco", "D-Link": "d-link", "Dahua": "zhejiang dahua",
    "Dell": "dell inc|dell emc", "Denon / Marantz": "d&m holdings|sound united", "Dreame": "dreame", "Dyson": "dyson",
    "Epson": "seiko epson", "Espressif": "espressif", "EZVIZ": "hangzhou ezviz",
    "Fitbit": "fitbit", "Fortinet": "fortinet", "Foxconn": "hon hai|cloud network technology", "Garmin": "garmin",
    "GIGABYTE": "giga-byte", "Google": "google|nest labs", "Hikvision": "hangzhou hikvision", "Hisense": "hisense|qingdao hisense",
    "HONOR": "honor device", "HP": "hp inc|hewlett packard|hewlett-packard", "HTC": "htc corp", "Huawei": "huawei",
    "Intel": "intel corp", "iRobot": "irobot", "JBL / Harman": "harman", "Juniper": "juniper net",
    "Keenetic": "keenetic", "Kyocera": "kyocera", "Lenovo": "lenovo", "Lexmark": "lexmark", "LG": "lg elec|lg innotek",
    "LIFX": "lifi labs", "Linksys": "linksys", "Lite-On": "liteon|lite-on", "Logitech": "logitech",
    "MediaTek": "mediatek", "Meta": "facebook|oculus|meta platforms", "Microsoft": "microsoft", "Miele": "miele",
    "MikroTik": "routerboard|mikrotik", "Motorola": "motorola", "MSI": "micro-star", "Murata": "murata",
    "Nanoleaf": "nanoleaf", "Netatmo": "netatmo", "NETGEAR": "netgear", "Nintendo": "nintendo", "Nokia": "nokia",
    "Nordic": "nordic semi", "NVIDIA": "nvidia", "OnePlus": "oneplus", "OPPO": "guangdong oppo", "Panasonic": "panasonic",
    "Philips": "philips|signify|tp vision", "Pioneer": "pioneer", "QNAP": "qnap", "Qualcomm": "qualcomm",
    "Quectel": "quectel", "Raspberry Pi": "raspberry pi", "Razer": "razer", "realme": "realme",
    "Realtek": "realtek", "Reolink": "reolink", "Ring": "ring llc", "Roborock": "roborock|beijing roborock",
    "Roku": "roku", "Sagemcom": "sagemcom", "Samsung": "samsung", "Schneider Electric": "schneider elec",
    "Seagate": "seagate", "Sercomm": "sercomm", "Sharp": "sharp corp", "Shelly": "shelly|allterco",
    "Silicon Labs": "silicon lab", "Sonos": "sonos", "Sony": "sony", "Super Micro": "super micro", "SwitchBot": "woan tech",
    "Synology": "synology", "TCL": "tcl |shenzhen tcl|huizhou tcl", "Technicolor": "technicolor|vantiva", "Tenda": "tenda|shenzhen tenda",
    "Tesla": "tesla", "Texas Instruments": "texas instr", "Toshiba": "toshiba", "TP-Link": "tp-link", "Tuya": "tuya",
    "Ubiquiti": "ubiquiti", "Valve": "valve corp", "Vestel": "vestel", "vivo": "vivo mobile",
    "VMware": "vmware", "Western Digital": "western digital|wd ", "Withings": "withings", "Wistron": "wistron", "Wyze": "wyze",
    "Xerox": "xerox", "Xiaomi": "xiaomi|beijing xiaomi", "Yamaha": "yamaha", "Yeelight": "qingdao yeelink|yeelink", "Zebra": "zebra tech",
    "ZTE": "zte", "Zyxel": "zyxel", "AirTies": "airties",
}

if len(sys.argv) > 1:
    text = Path(sys.argv[1]).read_text("utf-8")
else:
    ask = urllib.request.Request(SOURCE, headers={"User-Agent": "vendors.py"})
    text = urllib.request.urlopen(ask, timeout=60).read().decode("utf-8")

rules = [(name, re.compile("(?:" + what + ")", re.I)) for name, what in MAKERS.items()]
found = {name: set() for name in MAKERS}
for row in csv.DictReader(io.StringIO(text)):
    maker = row["Organization Name"].strip()
    name = next((n for n, rule in rules if rule.match(maker)), None)
    if name:
        found[name].add(bytes.fromhex(row["Assignment"]))

out = bytearray()
for name in sorted(found, key=str.casefold):
    prefixes = sorted(found[name])
    print(f"{len(prefixes):6} {name}")
    if prefixes:
        label = name.encode()
        out += bytes([len(label)]) + label + len(prefixes).to_bytes(2, "little") + b"".join(prefixes)
target = Path(__file__).parent.parent / "src/net/vendors.bin"
target.write_bytes(out)
print(f"{sum(map(len, found.values()))} prefixes, {len(out)} bytes")

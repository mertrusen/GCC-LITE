//! The network as a text that phones understand when they see it as a QR code.

use crate::events::between;
use crate::lang::unescape;

#[derive(Clone, PartialEq, Debug)]
pub struct Guest {
    pub name: String,
    /// What the code says. Holds the password, so it is never written anywhere.
    pub text: String,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Why {
    /// Not connected, or Windows keeps the name of the network back
    NoNetwork,
    /// Everybody has an own name and password here, as in companies
    Personal,
    /// Windows shows the password only to administrators
    Locked,
}

impl Guest {
    /// From the profile that Windows keeps of the network
    pub fn from_profile(name: &str, xml: &str) -> Result<Guest, Why> {
        let kind = between(xml, "<authentication>", "</authentication>").unwrap_or("");
        let word = |s: &str| {
            let mut out = String::new();
            for c in s.chars() {
                if r#"\;,:""#.contains(c) {
                    out.push('\\');
                }
                out.push(c);
            }
            out
        };
        let name_word = word(name);
        let text = match kind {
            "open" if !xml.contains("<keyMaterial>") => format!("WIFI:T:nopass;S:{name_word};;"),
            // OWE hides the traffic but asks for no password.
            "OWE" => format!("WIFI:T:nopass;S:{name_word};;"),
            _ => {
                let key = between(xml, "<keyMaterial>", "</keyMaterial>").ok_or(Why::Personal)?;
                if xml.contains("<protected>true</protected>") {
                    return Err(Why::Locked);
                }
                let kind = if matches!(kind, "open" | "shared") { "WEP" } else { "WPA" };
                format!("WIFI:T:{kind};S:{name_word};P:{};;", word(&unescape(key)))
            }
        };
        let hidden = xml.contains("<nonBroadcast>true</nonBroadcast>");
        let text = if hidden { text.replacen(";;", ";H:true;;", 1) } else { text };
        Ok(Guest { name: name.into(), text })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HOME: &str = "<WLANProfile><MSM><security><authEncryption><authentication>WPA2PSK</authentication>\
        </authEncryption><sharedKey><keyType>passPhrase</keyType><protected>false</protected>\
        <keyMaterial>a;b&amp;c. </keyMaterial></sharedKey></security></MSM></WLANProfile>";

    #[test]
    fn what_a_phone_reads() {
        let text = |xml: &str| Guest::from_profile("Ev: 1", xml).map(|g| g.text);
        // The end of a password may be a space or a dot.
        assert_eq!(text(HOME).unwrap(), r"WIFI:T:WPA;S:Ev\: 1;P:a\;b&c. ;;");
        assert_eq!(text(&HOME.replace("false", "true")), Err(Why::Locked));
        let work = "<authentication>WPA2</authentication><useOneX>true</useOneX>";
        assert_eq!(text(work), Err(Why::Personal));
        assert_eq!(text("<authentication>open</authentication>").unwrap(), r"WIFI:T:nopass;S:Ev\: 1;;");
        assert!(text(&HOME.replace("WPA2PSK", "open")).unwrap().starts_with("WIFI:T:WEP;"));
        let hidden = format!("<nonBroadcast>true</nonBroadcast>{HOME}");
        assert!(text(&hidden).unwrap().ends_with("H:true;;"));
    }
}

<p align="center"><img src="assets/logo.png" width="112" alt="GCC LITE logosu: renkli bir ışık halkasının içinde fan"></p>

<h1 align="center">GCC LITE</h1>

<p align="center">
  GIGABYTE anakartlar için fan, ışık, sıcaklık, disk, bellek, WiFi ve güncelleme programı.<br>
  1,1 MB'lık tek program, çekirdek sürücüsü yok.
</p>

<p align="center"><a href="README.md">English</a> · <b>Türkçe</b></p>

<p align="center"><img src="docs/tr/system-dark.png" alt="İşlemci, ekran kartı, bellek ve SSD'nin kullanımını ve sıcaklığını gösteren Sistem sayfası">
  <br>
  <sub>Sistem sayfası: işlemci, ekran kartı, bellek ve SSD'nin yükü, sıcaklığı ve son bir dakikası, canlı.</sub></p>

GCC LITE, GIGABYTE Control Center'ın günlük işlerini Rust ile yazılmış tek bir küçük programla yapar. Bağımsız bir projedir, GIGABYTE ile bağlantısı yoktur.

| | GIGABYTE Control Center | GCC LITE |
| --- | --- | --- |
| Diskte | 603 MB, 656 dosya | 1,1 MB, 1 dosya |
| Arka planda bellek | 30 MB (yalnızca fan hizmeti) | 2,4 MB (tepside) |
| Donanıma erişim | kendi çekirdek sürücüsü | BIOS'taki arayüz, sürücü yok |

<sub>Windows 11 kurulu tek bir bilgisayarda ölçüldü: GCC 26.11.17.01 ve GCC LITE 0.9.0'ın bir deneme derlemesi. GCC LITE tepside ölçülebilir işlemci süresi kullanmadı.</sub>

## Neler yapar

<table>
<tr>
<td width="50%" valign="top">
<img src="docs/tr/home-dark.png" alt="Sıcaklıklar, fanlar, profiller ve voltajlarla Ana sayfa">

### Ana sayfa

- Kartın sıcaklıkları, fan devirleri ve voltajları tek sayfada.
- Bütün fanların profilini tek tıkla değiştir.
- Yeni sürümler, disklerin sağlığı ve bellek kısaca.

</td>
<td width="50%" valign="top">
<img src="docs/tr/fans-dark.png" alt="Fan eğrisiyle Fanlar sayfası">

### Fanlar

- Her fan için yedi noktalı eğri. Eğriyi karttaki çip uygular, program kapalıyken de çalışır.
- Eğrileri profil olarak kaydet, tepsiden profil değiştir.
- Soğukken kasa fanını durdur.
- **Fanı bul**, seçtiğin fanı 15 saniye hızlandırır, böylece hangisi olduğunu görürsün.
- **İlk ayara dön**, çipin eski ayarını geri yükler.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/tr/lighting-dark.png" alt="Efektler ve renk seçiciyle Işıklar sayfası">

### Işıklar

- Sabit, nefes, yanıp sönme, çift yanıp sönme, renk döngüsü, rastgele ve dalga.
- Kart ışıkları, 12 V şeritler ve ARGB başlıkları; hepsi birden ya da tek tek.
- Efektleri karttaki denetleyici oynatır. Arka planda bir şey çalışmak zorunda değildir.

</td>
<td width="50%" valign="top">
<img src="docs/tr/updates-dark.png" alt="Kurulu ve yayımlanmış BIOS sürümüyle Güncellemeler sayfası">

### Güncellemeler

- BIOS'u ve sürücüleri GIGABYTE'ın kendi güncelleme listesiyle karşılaştırır.
- Liste haftalarca geriden gelebildiği için yeni BIOS'u GIGABYTE'ın indirme sunucusunda da arar.
- Emin olamadığında tahmin etmez, bunu açıkça söyler.
- Bağlantılar tarayıcında açılır. Program kendisi hiçbir şey indirip kurmaz.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/tr/drives-dark.png" alt="Sağlık ve SMART kayıtlarıyla Diskler sayfası">

### Diskler

- NVMe ve SATA disklerin sağlığı, kalan ömrü, sıcaklığı ve SMART kayıtları.
- Bir disk sorun bildirirse haber verir.
- Yalnızca okur, disklere hiçbir şey yazmaz.

</td>
<td width="50%" valign="top">
<img src="docs/tr/memory-dark.png" alt="Modüller ve en çok bellek kullanan programlarla Bellek sayfası">

### Bellek

- Her yuvadaki modül, hızı ve voltajı.
- En çok bellek kullanan programlar.
- Bellek tek kanalda ya da olabileceğinden yavaş çalışıyorsa bunu söyler.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/tr/latency-dark.png" alt="Modem ve internet için birer çizgiyle WiFi gecikme ölçümü">

### WiFi gecikmesi

- Takılmanın WiFi'den mi internetten mi geldiğini gösterir.
- Oyun modu, oynarken bağdaştırıcının başka ağları aramasını engeller.

</td>
<td width="50%" valign="top">
<img src="docs/tr/compass-dark.png" alt="Dört yöndeki sinyalle WiFi pusulası">

### WiFi pusulası

- Sen anteni çevirirken sinyali ölçer ve en iyi yönü söyler.
- Ağ, kanal, bağlantı hızı ve sinyalin canlı grafiği.

</td>
</tr>
</table>

Türkçe ve İngilizce, açık ve koyu görünümlüdür.

Hız aşırtma ve bellek modüllerinin ışıkları yoktur.

## Hangi kartlarda çalışır

**Şimdiye dek gerçek donanımda yalnızca X870 AORUS ELITE WIFI7 ICE üzerinde denendi.** Öteki kartlar benzetimle sınandı. Kendi kartında denersen lütfen [nasıl çalıştığını yaz](https://github.com/mertrusen/GCC-LITE/issues/new?template=board.yml).

| Sayfa | Gereken |
| --- | --- |
| Fanlar, sıcaklıklar, voltajlar | ITE IT8686E, IT8688E, IT8689E, IT8696E ya da IT8698E çipi ve BIOS'ta GIGABYTE'ın donanım arayüzü. IT8791E ya da IT87952E üzerindeki ek başlıklar da desteklenir. |
| Işıklar | USB'den bağlı bir ITE ışık denetleyicisi (`048D:5711`, `5702`, `5701`, `8297` ya da `8950`) |
| Güncellemeler | GIGABYTE'ın güncelleme listesinde bulunan bir kart |
| Sistem, Diskler, Bellek, WiFi | 64 bit Windows kurulu herhangi bir bilgisayar |

BIOS'unda arayüzün bulunduğu bilinen kartların listesi [İngilizce sayfada](README.md#supported-boards).

Program tanımadığı kartlarda fan, sıcaklık ve ışık adlarını tahmin eder ve bunu ekranda belirtir. Işıkları fan çipine bağlı kartlar (örneğin H610M S2H) Işıklar sayfasında desteklenmez. Başka markaların donanımına hiç dokunulmaz.

## İndirme

> [!IMPORTANT]
> **Henüz hazır indirme yok.** Antivirüsler, ücretli imzası olmayan yeni programları sık sık yanlışlıkla engelliyor; bu, GCC LITE'ın deneme derlemelerinin de başına geldi. Konu antivirüs firmasıyla çözülünce dosyalar burada yayımlanacak. O zamana kadar programı [kendin derleyebilirsin](#derleme).

İki dosya olacak:

- **`GCC-LITE-Setup.exe`** programı kurar, Başlat menüsüne ekler ve Windows ile birlikte tepside başlatır. İki program aynı fanları yönetmesin diye GCC'nin fan hizmetini de kapatabilir.
- **`GCC-LITE-Portable.exe`** kurulum istemeden her klasörden çalışır.

Windows 11'de denendi, Windows 10'da da çalışması beklenir. Fanlar ile işlemci ve bellek sıcaklığı yönetici izni ister. Kurulu program bu izni Windows açılırken alır, taşınabilir sürümde bunun için bir düğme vardır. Geri kalan her şey izinsiz çalışır.

Kaldırmak için Windows'ta **Ayarlar → Uygulamalar** sayfasını kullan. Fanlar, programdan önceki ayarlarına döner.

Dosyalar bu depodaki kaynaktan GitHub'ın sunucularında derlenir. İndirdiğin dosya için bunu şu komutla doğrulayabilirsin:

```powershell
gh attestation verify GCC-LITE-Setup.exe --repo mertrusen/GCC-LITE
```

Dosyalar imzasız olduğu için Windows SmartScreen ilk açılışta soru sorabilir. Antivirüsün bir dosyayı engellerse korumayı kapatma, yanlış alarmı antivirüsün üreticisine bildir.

## Güvenlik önlemleri

- Fan eğrisi her zaman %100'de biter. İşlemci fanı %20'nin, pompa %60'ın altına indirilemez; ayar dosyasını elle değiştirmek de bunu aşmaz.
- Çipe yazılan her değer geri okunur. Biri tutmazsa eski ayar geri yüklenir.
- Fanların ilk ayarı, ilk değişiklikten önce kaydedilir.
- Yalnızca fan çiplerinin yazmaçlarına yazılabilir. Diskler ve bellek modülleri yalnızca okunur.
- Windows ile başlayan kopya `Program Files` klasöründedir; yönetici izni olmayan programlar onu değiştiremez.

Yine de donanımının ayarlarını değiştirir, sorumluluk sana aittir.

## Gizlilik

Hesap yoktur, kullanım verisi toplanmaz. Programın bağlandığı yerler:

| Adres | Ne için | Ne zaman |
| --- | --- | --- |
| `mb.download.gigabyte.com` | BIOS ve sürücü listeleri | Günde bir kez ya da **Şimdi denetle** düğmesiyle |
| `api.github.com` | GCC LITE'ın yeni sürümü var mı | Yukarıdaki denetimle birlikte |
| Modemin ve `1.1.1.1` | Gecikme ölçümünün ping'leri | Yalnızca ölçüm sürerken |

Günlük denetim ayarlardan kapatılabilir.

## Nasıl çalışır

GIGABYTE'ın BIOS'u fan çipini okuyup yazan işlevler sunar, Windows'un içinde de bunları çağırabilen bir sürücü vardır (ACPI-WMI). GCC LITE bu işlevleri kullanır, bu yüzden çekirdek sürücüsü kurması gerekmez. İki program aynı anda bir çipe dokunmasın diye GCC'nin ve yaygın izleme programlarının kullandığı kilitleri kullanır.

Fan eğrileri fan çipinde, ışık efektleri ışık denetleyicisinde saklanır. İkisi de program kapalıyken çalışmaya devam eder.

## Derleme

[Rust](https://rustup.rs) 1.88 ya da yenisi gerekir. GNU araç zinciriyle Visual Studio ve Windows SDK istemez:

```powershell
rustup toolchain install stable-x86_64-pc-windows-gnu
```

```powershell
cargo +stable-x86_64-pc-windows-gnu build --release
```

Program `target\release\gcc-lite.exe` olarak çıkar. Kendi derlemen de yeni ve imzasız bir program olduğu için antivirüsün tepki verebilir.

Testleri `cargo test` çalıştırır. Testler sahte çipler kullanır, donanımına dokunmaz. GitHub'ın sunucularında her değişiklik ayrıca Microsoft Defender ile taranır; [bir betik](tools/try-setup.ps1) programı kurar, bütün sayfalarını açar, günceller ve yeniden kaldırır.

## Lisans

[MIT](LICENSE)

GCC LITE'ın GIGABYTE ile bağlantısı yoktur; GIGABYTE tarafından onaylanmaz ve desteklenmez. GIGABYTE, AORUS ve GIGABYTE Control Center, GIGA-BYTE Technology Co., Ltd. şirketinin adları ve markalarıdır. Bu depoda GIGABYTE'a ait kod, görsel ya da dosya yoktur.

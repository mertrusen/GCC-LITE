<p align="center">
  <a href="https://github.com/mertrusen/GCC-LITE/releases/latest"><img src="docs/banner.png" alt="GCC LITE: GIGABYTE anakartlar için fan, ışık, sıcaklık, disk, ağ ve güncelleme programı"></a>
</p>

<h1 align="center">GCC LITE</h1>

<p align="center">
  GIGABYTE ve AORUS anakartlar için GIGABYTE Control Center'ın hafif alternatifi:<br>
  fan, RGB ışık, sıcaklık, disk, bellek, ağ ve güncellemeler 1,5 MB'lık tek programda, çekirdek sürücüsü yok.
</p>

<p align="center">
  <a href="https://github.com/mertrusen/GCC-LITE/releases/latest/download/GCC-LITE-Setup.exe"><img src="https://img.shields.io/badge/WINDOWS_%C4%B0%C3%87%C4%B0N_%C4%B0ND%C4%B0R-0f766e?style=for-the-badge" height="40" alt="Windows için indir"></a>
  <br>
  <sub>Ücretsiz, 64 bit Windows için. Kurmak istemezsen: <a href="https://github.com/mertrusen/GCC-LITE/releases/latest/download/GCC-LITE-Portable.exe">taşınabilir sürüm</a></sub>
</p>

<p align="center">
  <a href="#neler-yapar">Neler yapar</a> · <a href="#gigabyte-control-center-ile-karşılaştırma">Karşılaştırma</a> · <a href="#hangi-kartlarda-çalışır">Hangi kartlarda çalışır</a> · <a href="README.md">English</a>
</p>

<p align="center"><img src="docs/tr/system-dark.png" alt="İşlemci, ekran kartı, bellek ve SSD'nin kullanımını ve sıcaklığını gösteren Sistem sayfası">
  <br>
  <sub>Sistem sayfası: işlemci, ekran kartı, bellek ve SSD'nin yükü, sıcaklığı ve son bir dakikası, canlı.</sub></p>

GCC LITE, GIGABYTE Control Center'ın günlük işlerini Rust ile yazılmış tek bir küçük programla yapar. Bağımsız bir projedir, GIGABYTE ile bağlantısı yoktur.

## GIGABYTE Control Center ile karşılaştırma

| | GIGABYTE Control Center | GCC LITE |
| --- | ---: | ---: |
| Diskteki boyut | 603 MB, 656 dosya | **1,5 MB, 1 dosya** |
| Pencere kullanılabilir olana kadar | 4,0 – 4,3 sn | **0,05 sn** |
| Açılışta harcanan işlemci süresi | 4,3 – 4,7 sn | **0,2 – 0,4 sn** |
| Bellek, ana sayfa | 148 – 157 MB | **4 MB** |
| Bellek, ışık sayfası | 179 MB | **6 MB** |
| Bellek, güncelleme sayfası | 168 MB | **6 MB** |
| Bellek, WiFi sayfası | 225 MB | **6 MB** |
| Arka planda bellek | 45 MB | **2 MB** |
| Donanıma erişim | kendi çekirdek sürücüsü | BIOS'taki arayüz |
| Sürücü ve BIOS'u kendisi kurar | evet | hayır, GIGABYTE'ın bağlantısını açar |
| Hız aşırtma, bellek modülü ışıkları | var | yok |

<sub>Tek bir bilgisayarda ölçüldü (Ryzen 7 9700X, Windows 11), başka bilgisayarlarda sayılar değişir. GCC 26.11.17.01 ve GCC LITE 1.0.0. Bellek, Görev Yöneticisi'nin gösterdiği özel çalışma kümesidir. GCC için yalnızca <code>GCC.exe</code> sayıldı, arka planda fan hizmeti de dahil. GCC'nin boyutunun 260 MB'ı indirdiği kurulum dosyalarıdır.</sub>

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
- Değişiklikler ayrı bir profile hemen kaydedilir, **Geri al** ile geri alınır. Varsayılan profil hep olduğu gibi kalır.
- Soğukken kasa fanını durdur.
- **Fanı bul**, seçtiğin fanı 15 saniye hızlandırır, böylece hangisi olduğunu görürsün.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/tr/lighting-dark.png" alt="Bölgeler, efektler ve renk seçiciyle Işıklar sayfası">

### Işıklar

- Sabit, nefes, renk döngüsü, dalga ve sıcaklığa göre değişen renk.
- Bütün bölgeler birlikte, birkaçı grup olarak ya da her biri ayrı.
- Çoğu efekti karttaki denetleyici kendisi oynatır. Dalga ve sıcaklık için programın tepside açık olması yeter.

</td>
<td width="50%" valign="top">
<img src="docs/tr/history-dark.png" alt="Kullanım, sıcaklık ve gücün geçmişini gösteren grafikler">

### Geçmiş

- İşlemci, ekran kartı, bellek ve SSD'nin son bir dakikası, on dakikası ya da bir saati: kullanım, sıcaklık ve güç.
- Fareyi grafiğin üstüne getirince o saniyenin değerleri görünür.
- İstersen pencere kapalıyken de kaydeder.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/tr/checkup-dark.png" alt="Sorunları ve çözen düğmeleri gösteren Sorunlar sayfası">

### Sorunlar

- Neyin yanlış olduğunu bulur ve ne yapacağını söyler: ışıklara karışan başka program, yavaş çalışan bellek, ısınan parça, bozulan disk, ani kapanma.
- Çoğu tek düğmeyle çözülür.

</td>
<td width="50%" valign="top">
<img src="docs/tr/updates-dark.png" alt="Kurulu ve yayımlanmış BIOS sürümüyle Güncellemeler sayfası">

### Güncellemeler

- BIOS'u ve sürücüleri GIGABYTE'ın kendi güncelleme listesiyle karşılaştırır.
- Liste haftalarca geriden gelebildiği için yeni BIOS'u GIGABYTE'ın indirme sunucusunda da arar.
- Emin olamadığında tahmin etmez, bunu açıkça söyler.
- BIOS ve sürücüler tarayıcında açılır, program onları kendisi kurmaz.
- GCC LITE'ın yeni sürümünü tek tuşla, ayarlarını koruyarak kurar.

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
<img src="docs/tr/processor-dark.png" alt="Bütün çekirdekler, en çok çalışan programlar ve özelliklerle İşlemci sayfası">

### İşlemci ve bellek

- Bütün çekirdekler canlı, en çok işlemci kullanan programlar ve işlemcinin özellikleri.
- Her yuvadaki bellek modülü; olabileceğinden yavaş çalışıyorsa söyler.

</td>
</tr>
</table>

### Ağ

<table>
<tr>
<td width="50%" valign="top">
<img src="docs/tr/radar-dark.png" alt="Çevredeki ağları gösteren WiFi radarı">

### Radar ve kanallar

- Çevrendeki bütün ağlar tek bakışta, bir de en boş kanal.

</td>
<td width="50%" valign="top">
<img src="docs/tr/speed-dark.png" alt="İndirme, yükleme ve grafikle hız testi">

### Hız testi

- İndirme ve yükleme hızını ölçer; sınırın WiFi mi, kablo mu, internet paketin mi olduğunu söyler.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/tr/devices-dark.png" alt="Ağdaki cihazların listesi">

### Cihazlar

- Modemine şu an bağlı olan cihazlar, adı, modeli ya da markasıyla. İstersen tanımadığı bir cihaz bağlanınca haber verir.

</td>
<td width="50%" valign="top">
<img src="docs/tr/guest-dark.png" alt="Misafiri WiFi'ye bağlayan QR kodu">

### Misafir kodu

- Misafir telefonunun kamerasını QR koduna tutar ve bağlanır. Kimse şifre yazmaz.

</td>
</tr>
<tr>
<td width="50%" valign="top">
<img src="docs/tr/latency-dark.png" alt="Modem ve internet için birer çizgiyle gecikme ölçümü">

### Gecikme

- Takılmanın WiFi'den mi internetten mi geldiğini gösterir.
- Oyun modu, oynarken bağdaştırıcının başka ağları aramasını engeller.

</td>
<td width="50%" valign="top">
<img src="docs/tr/compass-dark.png" alt="Dört yöndeki sinyalle WiFi pusulası">

### Pusula

- Sen anteni çevirirken sinyali ölçer ve en iyi yönü söyler.

</td>
</tr>
</table>

Dahası da var: WiFi kopmalarının nedenleriyle kaydı, takılan WiFi'yi kendisi yenileyen onarım ve yavaş bağlantıyı ya da bozuk portu bulan ağ kablosu sayfası.

Türkçe, İngilizce, Çince, Rusça, İspanyolca, Portekizce ve Almanca konuşur; açık ve koyu görünümü vardır. Saatin yanındaki simge logoyu ya da işlemci sıcaklığını gösterebilir, tamamen de gizlenebilir.

Hız aşırtma ve bellek modüllerinin ışıkları yoktur.

## Hangi kartlarda çalışır

Kartının adının başına bak. `B650` yazıyorsa B650M ve B650I, `B850` yazıyorsa B850M de dahildir.

| | Seri | Fanlar | Işıklar | Güncellemeler |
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
| **İş istasyonu** | TRX50, WRX90, W790, X299 | ⚠️ | ✅ | ⚠️ |
| **Daha eski** | Z270, H270, Z170 | ❌ | ❌ | ⚠️ |

✅ çalışması beklenir · ⚠️ modele ya da BIOS sürümüne bağlı · ❌ çalışmaz

**Şimdiye dek gerçek donanımda denenen kart: X870 AORUS ELITE WIFI7 ICE.** Tablonun geri kalanı, serilerin çipleri ve BIOS'u hakkında bilinenlere dayanır. Kendi kartında denersen lütfen [nasıl çalıştığını yaz](https://github.com/mertrusen/GCC-LITE/issues/new?template=board.yml).

- Sistem, Diskler, Bellek ve Ağ sayfaları 64 bit Windows kurulu her bilgisayarda çalışır.
- Fan sütununda ⚠️ varsa önce en yeni BIOS'u kur: bazı AM4 kartlarına gereken arayüz sonradan, güncellemeyle geldi.
- Bazı B760, B860, Z890, H610, H810 ve Q870 kartları ışıklarının bir kısmını fan çipiyle yönetir. GCC LITE bu ışıkları ayarlayamaz.
- Program tanımadığı kartlarda fan, sıcaklık ve ışık adlarını tahmin eder ve bunu ekranda belirtir. Başka markaların donanımına hiç dokunulmaz.

<details>
<summary><b>Gereken çipler</b></summary>

<br>

| Sayfa | Gereken |
| --- | --- |
| Fanlar, sıcaklıklar, voltajlar | ITE IT8686E, IT8688E, IT8689E, IT8696E ya da IT8698E çipi ve BIOS'ta GIGABYTE'ın donanım arayüzü. IT8791E ya da IT87952E üzerindeki ek başlıklar da desteklenir. |
| Işıklar | USB'den bağlı bir ITE ışık denetleyicisi (`048D:5711`, `5702`, `5701`, `8297` ya da `8950`) |
| Güncellemeler | GIGABYTE'ın güncelleme listesinde bulunan bir kart |
| Sistem, Diskler, Bellek, Ağ | 64 bit Windows kurulu herhangi bir bilgisayar |

BIOS'una tek tek bakılan kartların listesi [İngilizce sayfada](README.md#supported-boards).

</details>

## İndirme

En yeni sürüm [sürümler sayfasında](https://github.com/mertrusen/GCC-LITE/releases/latest):

- **`GCC-LITE-Setup.exe`** programı kurar, Başlat menüsüne ekler ve Windows ile birlikte tepside başlatır. İki program aynı fanları yönetmesin diye GCC'nin fan hizmetini de kapatır.
- **`GCC-LITE-Portable.exe`** kurulum istemeden her klasörden çalışır.

> [!NOTE]
> Dosyalar imzasız, çünkü imza her yıl para ister. Windows SmartScreen ilk açılışta soru sorabilir; antivirüsler de yeni ve imzasız programları bazen yanlışlıkla engeller. Bu, GCC LITE'ın deneme derlemelerinin de başına geldi. Sende de olursa korumayı kapatma: yanlış alarmı antivirüsün üreticisine bildir ya da programı [kendin derle](#derleme).

Windows 11'de denendi, Windows 10'da da çalışması beklenir. Fanlar ile işlemci ve bellek sıcaklığı yönetici izni ister. Kurulu program bu izni Windows açılırken alır, taşınabilir sürümde bunun için bir düğme vardır. Geri kalan her şey izinsiz çalışır.

**Yeni sürümler** bu sayfadan gelir. Program haber verir; **Güncellemeler → Güncelle** yeni kurulumu GitHub'dan indirir, orada yayımlanan SHA-256 özetiyle karşılaştırır ve eskisinin üstüne kurar. Taşınabilir sürüm bunun yerine sürümler sayfasını açar.

Kaldırmak için Windows'ta **Ayarlar → Uygulamalar** sayfasını kullan. Fanlar, programdan önceki ayarlarına döner.

Dosyalar bu depodaki kaynaktan GitHub'ın sunucularında derlenir. İndirdiğin dosya için bunu şu komutla doğrulayabilirsin:

```powershell
gh attestation verify GCC-LITE-Setup.exe --repo mertrusen/GCC-LITE
```

## Sorular

**Hem fanlar hem RGB için GIGABYTE Control Center'ın yerini tutan tek bir program var mı?**
GCC LITE bunun için yapıldı. GIGABYTE ve AORUS masaüstü anakartların fan eğrilerini ve ışıklarını tek programdan ayarlar, yeni BIOS ve sürücü çıkmış mı diye de bakar.

**OpenRGB ve Fan Control'den farkı ne?**
OpenRGB birçok markanın ışığını, Fan Control da birçok markanın fanını yönetir. GCC LITE yalnızca GIGABYTE anakartlar içindir ama ikisini birden yapar. Bellekte, ekran kartında ya da başka markaların cihazlarında da ışığın varsa onlar için OpenRGB daha uygundur.

**GIGABYTE Control Center ya da RGB Fusion kurulu olmalı mı?**
Hayır, onların hiçbir parçasını kullanmaz. Biri kurulu kalacaksa ikisini aynı anda çalıştırma, yoksa ışıklar karışır. Sorunlar sayfası bunu fark eder ve GCC'yi kapatabilir.

**GIGABYTE ve AORUS dizüstü bilgisayarlarda çalışır mı?**
Fan ve ışık için hayır. Masaüstü anakartlar için yapıldı.

**Ücretsiz mi?**
Evet, MIT lisanslı, ücretsiz ve açık kaynak. Reklam ve hesap yok.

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
| `github.com` | GCC LITE'ın yeni sürümü | Yalnızca **Güncelle** düğmesine basınca |
| Modemin ve `1.1.1.1` | Ping | Gecikme ölçümü açıkken; bir de takılan WiFi'yi onarma özelliğini açarsan |
| Ev ağındaki cihazlar | Cihaz listesi ve adları | O sayfa açıkken; yeni cihaz uyarısını açarsan beş dakikada bir |
| `speed.cloudflare.com` | Hız testi, en çok 2 GB | Yalnızca sen başlatınca |

Günlük denetim ayarlardan kapatılabilir. Misafir kodundaki şifre Windows'tan okunur ve yalnızca ekranında çizilir; kaydedilmez ve gönderilmez.

## Nasıl çalışır

GIGABYTE'ın BIOS'u fan çipini okuyup yazan işlevler sunar, Windows'un içinde de bunları çağırabilen bir sürücü vardır (ACPI-WMI). GCC LITE bu işlevleri kullanır, bu yüzden çekirdek sürücüsü kurması gerekmez. İki program aynı anda bir çipe dokunmasın diye GCC'nin ve yaygın izleme programlarının kullandığı kilitleri kullanır.

Fan eğrileri fan çipinde, ışık efektlerinin çoğu ışık denetleyicisinde saklanır. Bunlar program kapalıyken de çalışmaya devam eder.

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

GCC LITE ücretsiz ve açık kaynaktır ([MIT](LICENSE)): isteyen kullanır, değiştirir ve paylaşır. Derlenmiş program Rust standart kitaplığından, windows-sys'ten ve mingw-w64'ten parçalar da içerir. Bunların bildirimleri [THIRD-PARTY-NOTICES.txt](THIRD-PARTY-NOTICES.txt) dosyasındadır ve her kopyayla birlikte gelir.

GCC LITE'ın GIGABYTE ile bağlantısı yoktur; GIGABYTE tarafından onaylanmaz ve desteklenmez. GIGABYTE, AORUS ve GIGABYTE Control Center, GIGA-BYTE Technology Co., Ltd. şirketinin adları ve markalarıdır. Bu depoda GIGABYTE'a ait kod ya da görsel yoktur. `src/hw` içindeki fan ve ışık tabloları, GIGABYTE Control Center'ın kart listelerinden alınan bilgileri içerir.

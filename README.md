# DeepL Basic

DeepL hesabınızla çalışan İngilizce arayüzlü masaüstü çeviri uygulaması. Çeviriler doğrudan cihazınızdan DeepL’e gider. Her kullanıcı kendi hesabının erişim hakları ve çeviri limitleriyle çalışır. [DeepL Remote MCP](https://developers.deepl.com/docs/mcp)

## Giriş

**Sign in with DeepL** düğmesi varsayılan tarayıcınızı açar. DeepL’de kullanmak istediğiniz hesabı seçin ve DeepL Basic’e erişim izni verin. Giriş tamamlandığında uygulamaya dönüp çeviri yapabilirsiniz. Bir ekip hesabında yöneticinin DeepL bağlayıcılarına izin vermesi gerekebilir.

**Remember me on this device** seçeneği sonraki açılışlarda oturumunuzu sürdürür. Oturum bilgileri kullanıcı hesabınıza ait yapılandırma dizininde saklanır. Varsayılan dizin Linux’ta `~/.config/deepl-basic`, Windows’ta `%APPDATA%\deepl-basic` ve macOS’ta `~/Library/Application Support/deepl-basic` konumundadır. Seçimi kaldırırsanız yeni oturum yalnızca bellekte tutulur. **Settings → Sign out of this device** uygulamadaki oturumu kapatır. Tarayıcıdaki oturumunuzu DeepL yönetir.

Önceki sürümdeki API anahtarları ve `DEEPL_API_KEY` bu sürümde kullanılmaz.

## Çeviri

Metni yazın veya yapıştırın. Yazmaya yarım saniye ara verdiğinizde çeviri otomatik başlar. Hedef dili değiştirdiğinizde mevcut metin yeni dile çevrilir. **Copy** sonucu panoya alır, **Clear** iki alanı temizler. Bağlantı hatasından sonra **Retry** ile yeniden deneyebilirsiniz.

**Settings → Appearance** menüsünden System, Paper, Ink, Sage veya Ocean renk düzenini seçebilirsiniz. Seçiminiz sonraki açılışta da kullanılır.

## Kısayollar ve arka plan

Seçili metni çevirmek için Linux ve Windows’ta `Ctrl+C`, macOS’ta `⌘C` tuşlarına art arda iki kez basın. Sistem tepsisinden veya macOS menü çubuğundan **Translate clipboard** seçeneğiyle de panodaki metni çevirebilirsiniz. **Settings → Close button** ayarı, pencere kapandığında uygulamanın arka planda kalmasını veya çıkmasını belirler.

macOS’ta çift kopyalama kısayolu için **Sistem Ayarları → Gizlilik ve Güvenlik → Giriş İzleme** izni gerekir. İzni verdikten sonra uygulamayı yeniden açın. Otomatik yapıştırma için **Erişilebilirlik** izni gerekir. Linux’ta tepsi simgesi, panoya arka planda erişim ve otomatik yapıştırma, masaüstü ortamınızın ve oturumunuzun sunduğu desteğe bağlıdır. Panoya arka planda erişilemeyen Wayland oturumlarında metni doğrudan uygulama penceresine yapıştırabilirsiniz.

## Platform paketleri

GitHub Actions’taki **Desktop packages** iş akışı aşağıdaki paketleri üretir. Her platformun paketi ilgili çalıştırmanın **Artifacts** bölümünde bulunur.

| Platform | Paket | Çalıştırma |
| --- | --- | --- |
| Windows 10 ve üzeri, x64 | `.exe` | Dosyayı açın. |
| macOS 13 ve üzeri, Apple Silicon ve Intel | `.app` içeren `.zip` | Arşivi açıp **DeepL Basic.app** dosyasını Uygulamalar klasörüne taşıyın. Paket geliştirici kimliğiyle imzalanmadığı için macOS ilk açılışta onay isteyebilir. |
| Linux x64 ve ARM64, glibc 2.28 ve üzeri | `.tar.gz` | Arşivi açıp `./deepl-basic` komutuyla çalıştırın. |
| Alpine Linux 3.23, x64 | `.tar.gz` | Arşivi açıp `./deepl-basic` komutuyla çalıştırın. |

Hazır paketleri çalıştırmak için Rust kurulumu gerekmez. Üç platformda da pencere yazılımsal olarak çizilir. Linux paketi X11 veya Wayland masaüstü oturumunun kütüphanelerini kullanır. X11 için Xlib, Xlib-XCB ve libxkbcommon-x11, Wayland için libwayland-client ve libxkbcommon gerekir. Fontconfig, uygulamaya gömülü yazı tiplerinin kapsamadığı karakterler için kullanılır. DeepL’e giriş için bir tarayıcı, internet bağlantısı ve sistem CA sertifikaları gerekir.

### Kaynaktan derleme

Rust 1.95 veya üzeri ve platformun yerel derleme araçlarıyla derleyin.

```sh
cargo build --release --locked
```

Çıktı Windows’ta `target/release/deepl-basic.exe`, Linux ve macOS’ta `target/release/deepl-basic` yolundadır. Windows’ta kaynaktan derlerken MSVC ve Windows SDK, macOS’ta Xcode Command Line Tools kullanılır.

Linux x64 için glibc 2.28 uyumlu arşivi Zig 0.17.1 ve Rust kurulu bir ortamda `bash scripts/package-linux.sh x86_64-unknown-linux-gnu` komutuyla oluşturabilirsiniz. Arşiv `target/dist` altında oluşturulur. ARM64 ve Alpine arşivlerinin derleme ortamları GitHub Actions iş akışında tanımlıdır.

macOS’ta Xcode Command Line Tools ve Rust kuruluysa `bash scripts/package-macos.sh` komutuyla yerel mimarinize uygun `.app` arşivini oluşturabilirsiniz. Diğer mimari için Rust hedefini ekledikten sonra betiğe `aarch64-apple-darwin` veya `x86_64-apple-darwin` hedefini geçin. Arşiv `target/dist` dizinine yazılır.

### Linux masaüstü kısayolu

Aşağıdaki komutları Linux paketini açtığınız klasörde çalıştırın. Masaüstü girdisinin uygulamayı bulabilmesi için `~/.local/bin` masaüstü oturumunuzun `PATH` değerinde olmalıdır.

```sh
install -Dm755 deepl-basic ~/.local/bin/deepl-basic
install -Dm644 logo.png ~/.local/share/icons/hicolor/48x48/apps/deepl-basic.png
install -Dm644 deepl-basic.desktop ~/.local/share/applications/deepl-basic.desktop
```

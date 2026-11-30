# DeepL Basic

DeepL hesabınızla çalışan İngilizce arayüzlü masaüstü çeviri uygulaması. Çeviriler doğrudan cihazınızdan DeepL’e gider. Her kullanıcı kendi hesabının erişim hakları ve çeviri limitleriyle çalışır. [DeepL Remote MCP](https://developers.deepl.com/docs/mcp)

## Giriş

**Sign in with DeepL** düğmesi varsayılan tarayıcınızı açar. DeepL’de kullanmak istediğiniz hesabı seçin ve DeepL Basic’e erişim izni verin. Giriş tamamlandığında uygulamaya dönüp çeviri yapabilirsiniz. Bir ekip hesabında yöneticinin DeepL bağlayıcılarına izin vermesi gerekebilir.

**Remember me on this device** seçeneği sonraki açılışlarda oturumunuzu sürdürür. Linux’ta oturum bilgileri kullanıcı yapılandırma dizinindeki `deepl-basic/session.json` dosyasına yalnızca dosya sahibinin okuyup yazabileceği izinlerle kaydedilir. Seçimi kaldırırsanız yeni oturum yalnızca bellekte tutulur. **Settings → Sign out of this device** uygulamadaki oturumu kapatır. Tarayıcıdaki oturumunuzu DeepL yönetir.

Önceki sürümdeki API anahtarları ve `DEEPL_API_KEY` bu sürümde kullanılmaz.

## Çeviri

Metni yazın veya yapıştırın. Yazmaya yarım saniye ara verdiğinizde çeviri otomatik başlar. Hedef dili değiştirdiğinizde mevcut metin yeni dile çevrilir. **Copy** sonucu panoya alır, **Clear** iki alanı temizler. Bağlantı hatasından sonra **Retry** ile yeniden deneyebilirsiniz.

**Settings → Appearance** menüsünden System, Paper, Ink, Sage veya Ocean renk düzenini seçebilirsiniz. Seçiminiz sonraki açılışta da kullanılır.

## Derleme ve çalıştırma

```sh
cargo build --release --locked
./target/release/deepl-basic
```

Derlenmiş dosya Rust kurulumu gerektirmez. Linux’ta pencere X11 veya Wayland üzerinde yazılımsal olarak çizilir. Sistem yazı tiplerinin bulunması için Fontconfig kullanılır. Giriş için bir tarayıcı ve internet bağlantısı gerekir.

### Masaüstü ikonu (Linux / Wayland)

Linux’ta pencere ve sistem tepsisi ikonları doğrudan ikili dosyaya gömülüdür. Wayland oturumlarında başlatıcı ve görev çubuğu ikonu için masaüstü girdisi ve PNG ikonu kopyalayabilirsiniz:

```sh
install -Dm644 assets/logo.png ~/.local/share/icons/deepl-basic.png
install -Dm644 assets/deepl-basic.desktop ~/.local/share/applications/deepl-basic.desktop
```

Windows derlemelerinde uygulama ikonu `build.rs` üzerinden `assets/logo.ico` ile `.exe` dosyasına gömülür; pencere ve görev çubuğu ikonu tüm platformlarda (Windows, Linux, macOS) çalışma zamanında da ayarlanır.

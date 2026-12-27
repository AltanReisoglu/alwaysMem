# Dosyalar ve gizlilik

[← README](../../README.tr.md) · [English](../files.md)

## Nerede ne var

Hepsi `~/.local/share/alwaysmem` klasöründedir. Yeri `ALWAYSMEM_DIR` ile değişir.

| Yol | Ne |
|---|---|
| `events/`, `content/` | Asıl kayıt. Yedeklenecek olan budur |
| `view.sqlite` | Arama ve bağlar için görünüm. Silinirse kayıttan yeniden kurulur |
| `gorunum/<proje>/` | Sizin okumanız için üretilen Markdown. Buradan düzeltilmez |
| `watcher.json`, `http.key` | Bellek ajanının ayarı ve HTTP anahtarı |
| `preferences.md` | Kurallarınız. Yalnızca siz yazarsınız, her uyanışta kelimesi kelimesine ajana gider, `[when: …]` taşıyanlar işten önce de |

## Gizlilik ve silme

- Dosyaları yalnızca sizin kullanıcınız okuyabilir, ama şifreli değildirler. Ajana verilen her metin, kullandığınız modele gider. Bellek ajanını açarsanız adımlar onun modeline de gider.
- Hook'lar açıkken ajanın mesajları, komutları ve çıktıları kaydedilir. Bilinen biçimdeki parola, anahtar ve token'lar diske yazılmadan çıkarılır. Her sırrı yakalayacağı garanti değildir.
- `forget` bir notu gizler. Metni gerçekten yok eden `erase` komutudur. Önce neyi sileceğini gösterir, sonra kopyalarını da siler:

```sh
alwaysmem erase n-4
alwaysmem erase --matching "555 0142"
alwaysmem erase --forgotten
```

`erase` yalnızca alwaysMem klasörünü temizler. Ajanın kendi konuşma dosyalarına, yedeklere ve modele daha önce gönderilmiş metne ulaşamaz.

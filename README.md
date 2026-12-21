# alwaysMem

Claude Code ve diğer yapay zekâ ajanları için kalıcı bellek. Bir oturumda öğrenilen tercih, karar ve bilgiler sonraki oturumlarda da bulunur. Rust ile yazıldı, tamamen bilgisayarınızda çalışır ve internete bağlanmaz.

İlk sürümdür. Linux'ta denendi.

## Kurulum

[Rust](https://rustup.rs) 1.89 veya üstü gerekir.

```sh
cargo install --locked --path crates/cli
claude mcp add --scope user alwaysmem -- ~/.cargo/bin/alwaysmem serve
```

İkinci komut, alwaysMem'i bütün projelerinizde Claude Code'a tanıtır. Claude artık anı kaydedebilir ve arayabilir, ama aramayı her zaman akıl etmez. Anıları kendiliğinden görmesi için `~/.claude/settings.json` dosyasına şu hook'ları da ekleyin:

```json
{
  "hooks": {
    "SessionStart": [
      {
        "matcher": "startup|clear|compact",
        "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }]
      }
    ],
    "UserPromptSubmit": [
      { "hooks": [{ "type": "command", "command": "~/.cargo/bin/alwaysmem hook", "timeout": 5 }] }
    ]
  }
}
```

Böylece oturum başında son 10 anı, her mesajda da o mesajla ortak kelimesi olan en fazla 5 anı Claude'a verilir. MCP destekleyen başka bir ajanda da `alwaysmem serve` komutunu stdio sunucusu olarak ekleyin.

## Terminalden kullanım

```sh
alwaysmem add "Test veritabanı 5433 portunda" --tag postgres
alwaysmem add "Kısa cevapları tercih ediyorum" --global
alwaysmem search "veritabanı portu"
alwaysmem list
alwaysmem update m1 "Test veritabanı 5434 portunda"
alwaysmem forget m1
alwaysmem compact
```

Bir anı, bulunduğunuz Git deposuna aittir; `--global` ile kaydedilenler her projede görünür. Bütün projelerde aramak için `--all` ekleyin.

## Nasıl çalışır

- **Kayıt:** Anılar `~/.local/share/alwaysmem/memories.jsonl` dosyasında, her satırda bir JSON kaydı olarak durur. Yeri `ALWAYSMEM_DIR` ile değişir. Her değişiklik dosyanın sonuna eklenir ve "kaydedildi" denmeden önce diske yazdırılır.
- **Arama:** Anahtar kelimeyle çalışır (BM25). Türkçe harf ve ekleri tanır: `kitap`, `kitabı` ve `KİTAPLARIM` birbirini bulur. Anlamca yakın ama kelimesi farklı anıları bulmaz; bunun için anıya etiket ekleyin.
- **Birden çok oturum:** Aynı anda açık oturumlar aynı dosyayı güvenle kullanır ve birbirinin kayıtlarını görür.

## Gizlilik

Dosyayı yalnızca sizin kullanıcınız okuyabilir, ama şifreli değildir; parola veya anahtar kaydetmeyin. `forget` bir anıyı gizler, metni ise `alwaysmem compact` çalıştırılana kadar dosyada kalır. Ajanın okuduğu anılar, kullandığınız modele gider.

## Geliştirme

```sh
cargo test --workspace
cargo clippy --workspace --all-targets
```

`crates/core` kayıt dosyasını ve aramayı, `crates/cli` komut satırını ve MCP sunucusunu içerir. Bellek konusundaki kaynak listesi [memories.md](memories.md) dosyasında.

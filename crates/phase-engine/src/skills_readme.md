# Kendi becerilerin / Your own skills

Bu klasöre koyduğun her `.md` dosyası bir beceridir: içindeki kelimelerden biri görevde geçince
phase o notu ajana verir. Dosyayı kaydetmen yeter, yeniden başlatmaya gerek yok.

Every `.md` file in this folder is a skill: when one of its words is in a task, phase hands the
note to the agent. Saving the file is enough, no restart needed.

```
---
name: fatura
title: Invoices
title.tr: Faturalar
when: fatura, invoice, bill
not: fatura adresi
---
- Faturalar "Belgeler\Faturalar\<yıl>" klasöründe durur, adı "2026-03 Elektrik.pdf" gibidir.
- Yeni bir fatura gelince önce indir, sonra bu ada çevirip o klasöre taşı.
```

- `when`: virgülle ayrılmış kelimeler / words, separated by commas.
- `not`: bunlardan biri geçerse kullanılmaz / the skill is left out when one of these appears.
- Aynı ada sahip hazır bir beceri varsa seninki geçerli olur / yours wins over a built-in one of
  the same name (`games`, `drawing`, `writing`, `forms`, `research`, `compare`, `files`,
  `spreadsheets`, `messages`, `media`, `windows-settings`, `feeds`).
- Kısa tut: 5–10 satır / keep it short: 5–10 lines.

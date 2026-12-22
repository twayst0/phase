---
name: feeds
title: Feeds and long lists
title.tr: Akış ve listeler
when: kaydır, aşağı in, akış, reels, shorts, anasayfada gez, yorumları oku, hepsini beğen, takipten çık, listeyi tara, scroll, feed, timeline, comments, unfollow
---
Long lists load while you scroll: what you see is only the beginning.
- Collecting or searching: scroll with "unit":"page", note what is new after each page, stop when the same entries come again or the end is reached. For a known word: `repeat` a scroll with "until":"the word".
- Doing the same with every entry (like, unfollow, mark as read): 5–10 per `act`, by text or id, slowly enough for the site ("pause_ms": 700); a warning about too many actions ends it.
- Reels / Shorts: the down key brings the next one; "until I say stop": {"type":"repeat","actions":[{"type":"key","keys":"down"}],"pause_ms":9000,"keep":true}.
- Count what you did; `done` names the number.

//! Optimizer search: accents and case do not matter, every word must be found, and common words lead to an area ("fps" to games).
use crate::about::{self, Area};
use crate::catalog::Item;
use dh_core::{i18n::I18n, nav::plain};

/// These name a whole area; the other words lead to it only when no tweak mentions them.
const NAMES: &str = "jogo jogos game games gaming desempenho performance rede network energia power privacidade privacy visual aparencia appearance look sistema system servicos services espaco space limpeza cleanup";

fn is_in(list: &str, w: &str) -> bool {
    list.split(' ').any(|k| k == w)
}

fn finds(hay: &str, area: Area, words: &[&str], widen: bool) -> bool {
    words.iter().all(|w| hay.contains(w) || (widen || is_in(NAMES, w)) && (is_in(area.words(), w) || w.len() >= 4 && area.words().split(' ').any(|k| k.starts_with(w))))
}

/// Best matches first; the order of the list when nothing is typed.
pub fn search<'a>(items: impl Iterator<Item = &'a Item>, query: &str, t: &I18n) -> Vec<&'a Item> {
    let q = plain(query);
    let words: Vec<&str> = q.split_whitespace().collect();
    let all: Vec<(&Item, String, String, Area)> = items.filter_map(|i| {
        let a = about::of(&i.id)?;
        // the name on the screen, the one of the catalogue, and everything that is said about it
        let title = plain(&format!("{} {}", a.name(t), i.title(t)));
        let hay = format!("{title} {} {}", plain(&format!("{} {} {}", a.gain(t), i.desc(t), a.area.name(t))), i.id.to_lowercase());
        Some((i, title, hay, a.area))
    }).collect();
    let pick = |widen| all.iter().filter(|(_, _, hay, a)| finds(hay, *a, &words, widen)).collect::<Vec<_>>();
    let mut hits = pick(false);
    if hits.is_empty() {
        hits = pick(true);
    }
    hits.sort_by_key(|(_, title, hay, _)| std::cmp::Reverse(words.iter().map(|w| if title.starts_with(w) { 4 } else if title.contains(w) { 3 } else { i32::from(hay.contains(w)) }).sum::<i32>()));
    hits.into_iter().map(|h| h.0).collect()
}

/// For what is not a tweak: every word typed starts one of `words`.
pub fn says(words: &str, query: &str) -> bool {
    let (words, q) = (plain(words), plain(query));
    q.split_whitespace().next().is_some() && q.split_whitespace().all(|w| words.split_whitespace().any(|k| k.starts_with(w)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::catalog;
    use dh_core::i18n::Lang;

    #[test]
    fn finds_what_people_type() {
        let t = I18n::new(Lang::Pt);
        let ids = |q: &str| search(catalog().listed(), q, &t).into_iter().map(|i| i.id.as_str()).collect::<Vec<_>>();
        assert_eq!(ids("").len(), catalog().listed().count());
        assert!(ids("memoria").contains(&"optimizer:optimizeRAM"));
        assert_eq!(ids("extensoes")[0], "tweak:showFileExtensions", "the name on the screen counts most");
        assert!(ids("desativar telemetria").iter().any(|i| i.to_lowercase().contains("telemetry")), "the long text counts too");
        let telemetry = ids("telemetria").len();
        assert!(telemetry > 0 && telemetry < ids("privacidade").len());
        assert!(!ids("fps").is_empty() && !ids("jogo").is_empty());
        assert!(ids("zzzz").is_empty());
        let en = I18n::new(Lang::En);
        assert_eq!(search(catalog().listed(), "right-click menu", &en)[0].id, "optimizer:classicContextMenu");
        assert!(says("Aplicativos do Windows bloatware", "aplic windows") && !says("DNS", "dnsx") && !says("DNS", " "));
    }

    /// The name of an area typed in full finds everything in it.
    #[test]
    fn the_name_of_an_area_finds_it_whole() {
        for lang in [Lang::Pt, Lang::En] {
            let t = I18n::new(lang);
            for a in Area::ALL {
                let found = search(catalog().listed(), a.name(&t), &t);
                let of = catalog().listed().filter(|i| about::of(&i.id).is_some_and(|x| x.area == a));
                for i in of {
                    assert!(found.iter().any(|f| f.id == i.id), "{} does not find {}", a.name(&t), i.id);
                }
            }
        }
    }
}

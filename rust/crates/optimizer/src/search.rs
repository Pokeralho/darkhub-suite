//! Optimizer search: accents and case do not matter, every word must be found, and common words lead to a goal ("fps" to games).
use crate::catalog::Item;
use dh_core::{i18n::I18n, nav::plain};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Goal {
    Games,
    Performance,
    Privacy,
    Network,
    Visual,
    Cleanup,
    System,
}

impl Goal {
    pub const ALL: [Goal; 7] = [Goal::Games, Goal::Performance, Goal::Privacy, Goal::Network, Goal::Visual, Goal::Cleanup, Goal::System];
    pub fn of(category: &str) -> Self {
        match category {
            "gaming" | "audio" => Goal::Games,
            "power" | "memory" | "performance" => Goal::Performance,
            "privacy" => Goal::Privacy,
            "network" => Goal::Network,
            "customization" | "visual" | "visuals" | "ui" => Goal::Visual,
            "storage" | "cleanup" => Goal::Cleanup,
            _ => Goal::System,
        }
    }
    pub fn key(self) -> &'static str {
        match self {
            Goal::Games => "optui.goal.games",
            Goal::Performance => "optui.goal.performance",
            Goal::Privacy => "optui.goal.privacy",
            Goal::Network => "optui.goal.network",
            Goal::Visual => "optui.goal.visual",
            Goal::Cleanup => "optui.goal.cleanup",
            Goal::System => "optui.goal.system",
        }
    }
    /// Words people type for it, in both languages.
    fn words(self) -> &'static str {
        match self {
            Goal::Games => "jogo jogos game games gaming gamer fps input lag stutter travada travadas engasgo",
            Goal::Performance => "desempenho performance rapido lento lentidao velocidade speed fast cpu ram memoria memory energia power bateria battery",
            Goal::Privacy => "privacidade privacy telemetria telemetry rastreamento tracking espionagem spy anuncio anuncios ads copilot recall ia ai cortana",
            Goal::Network => "rede network internet ping latencia latency wifi wi-fi dns conexao connection download",
            Goal::Visual => "visual aparencia appearance menu barra taskbar explorer explorador tema theme animacao animacoes animation transparencia",
            Goal::Cleanup => "limpeza limpar clean cleanup disco disk espaco space temp temporarios lixo junk cache",
            Goal::System => "sistema system servico servicos service services seguranca security update defender",
        }
    }
}

/// These name a whole goal; the other words lead to it only when no item mentions them.
const NAMES: &str = "jogo jogos game games gaming desempenho performance privacidade privacy rede network visual aparencia appearance limpeza cleanup sistema system";

fn is_in(list: &str, w: &str) -> bool {
    list.split(' ').any(|k| k == w)
}

fn finds(hay: &str, goal: Goal, words: &[&str], widen: bool) -> bool {
    words.iter().all(|w| hay.contains(w) || (widen || is_in(NAMES, w)) && (is_in(goal.words(), w) || w.len() >= 4 && goal.words().split(' ').any(|k| k.starts_with(w))))
}

/// Best matches first; the order of the list when nothing is typed.
pub fn search<'a>(items: impl Iterator<Item = &'a Item>, query: &str, t: &I18n) -> Vec<&'a Item> {
    let q = plain(query);
    let words: Vec<&str> = q.split_whitespace().collect();
    let all: Vec<(&Item, String, String, Goal)> = items.map(|i| {
        let goal = Goal::of(&i.category);
        let title = plain(&i.title(t));
        let hay = format!("{title} {} {} {}", plain(&i.desc(t)), plain(t.t(goal.key())), i.id.to_lowercase());
        (i, title, hay, goal)
    }).collect();
    let pick = |widen| all.iter().filter(|(_, _, hay, g)| finds(hay, *g, &words, widen)).collect::<Vec<_>>();
    let mut hits = pick(false);
    if hits.is_empty() {
        hits = pick(true);
    }
    hits.sort_by_key(|(_, title, hay, _)| std::cmp::Reverse(words.iter().map(|w| if title.starts_with(w) { 4 } else if title.contains(w) { 3 } else { i32::from(hay.contains(w)) }).sum::<i32>()));
    hits.into_iter().map(|h| h.0).collect()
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
        assert!(ids("desativar telemetria")[0].to_lowercase().contains("telemetry"));
        let telemetry = ids("telemetria").len();
        assert!(telemetry > 0 && telemetry < ids("privacidade").len());
        assert!(!ids("fps").is_empty() && !ids("jogo").is_empty());
        assert!(ids("zzzz").is_empty());
        let en = I18n::new(Lang::En);
        assert!(!search(catalog().listed(), "menu classic", &en).is_empty());
    }
    #[test]
    fn every_category_has_a_goal() {
        for i in catalog().listed() {
            assert!(Goal::of(&i.category) != Goal::System || matches!(i.category.as_str(), "system" | "security" | "services"), "{} ({})", i.id, i.category);
        }
    }
}

//! The menu as the cashier sees it: categories in the till's order, each with
//! a colour and an icon, dishes best-sellers first, and a search that finds
//! "бургер" in "Burger" (Uzbek Latin and Russian Cyrillic are both typed).

use std::collections::HashMap;

use alpha_pos_core::model::{Category, Product};
use slint::{Color, Image};

use crate::Icons;
use crate::theme::{hex, parse_hex};

/// Twelve calm tones for categories without their own colour.
const TONES: [u32; 12] = [0xE0782B, 0x2F7FD0, 0xD2493A, 0x3E9B5B, 0xC9932B, 0x8A5A3C, 0xC0508A, 0x1F9AA0, 0xCF5E2E, 0x7A5AC8, 0x9A7A20, 0x5B6B7E];

/// "Pitsa margaritta katta" → ("Pitsa margaritta", "Katta", 3): a dish name
/// that ends in a size (katta/orta/kichik, their Russian and English words,
/// or a volume like "0.5 l"), its base, the size as shown, and an order
/// (small → large) for the picker.
pub fn split_size(name: &str) -> Option<(String, String, u32)> {
    let trimmed = name.trim();
    // A volume first: "Micco 0.5 l", "Cola 1,5 l", "Suv 500 ml".
    let lower = trimmed.to_lowercase();
    if let Some(unit) = ["ml", "мл", "l", "л"].into_iter().find(|u| lower.ends_with(u)) {
        let without = trimmed[..trimmed.len() - unit.len()].trim_end();
        let (stem, number) = without.rsplit_once(char::is_whitespace).unwrap_or(("", without));
        if let Ok(value) = number.replace(',', ".").parse::<f32>()
            && !stem.trim().is_empty()
        {
            let litres = if unit == "ml" || unit == "мл" { value / 1000.0 } else { value };
            return Some((stem.trim().to_string(), format!("{number} {unit}"), (litres * 1000.0) as u32));
        }
    }
    let (base, last) = trimmed.rsplit_once(char::is_whitespace)?;
    let base = base.trim();
    if base.is_empty() {
        return None;
    }
    let rank = match fold(last).as_str() {
        "mini" => 5,
        "kichik" | "kichkina" | "malenkaya" | "malaya" | "small" => 10,
        "orta" | "o'rta" | "srednyaya" | "medium" => 20,
        "katta" | "bolshaya" | "large" | "big" => 30,
        "maxi" | "xl" => 40,
        _ => return None,
    };
    Some((base.to_string(), capitalized(last), rank))
}

/// The menu's dishes as tiles: the sizes of one dish (same category, same
/// name but the size) become one tile, its sizes small to large; any other
/// dish is a tile of its own. The order of first appearance is kept.
pub fn group_sizes<'a>(list: Vec<&'a Product>) -> Vec<Vec<&'a Product>> {
    let mut tiles: Vec<Vec<&'a Product>> = Vec::new();
    let mut at: HashMap<(Option<i64>, String), usize> = HashMap::new();
    for p in list {
        match split_size(&p.name) {
            Some((base, _, _)) => {
                let key = (p.category_id, fold(&base));
                match at.get(&key) {
                    Some(&i) => tiles[i].push(p),
                    None => {
                        at.insert(key, tiles.len());
                        tiles.push(vec![p]);
                    }
                }
            }
            None => tiles.push(vec![p]),
        }
    }
    for tile in tiles.iter_mut().filter(|t| t.len() > 1) {
        tile.sort_by_key(|p| split_size(&p.name).map_or(0, |s| s.2));
    }
    tiles
}

/// "pitsa burgerli" → "Pitsa burgerli": the menu as typed, a capital first.
pub fn capitalized(name: &str) -> String {
    let mut chars = name.trim().chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// The rail's "All" entry: every dish, those without a category too.
pub const ALL: i64 = -1;

pub struct Menu {
    pub categories: Vec<Category>,
    pub products: Vec<Product>,
    tones: HashMap<i64, Color>,
    by_category: HashMap<i64, Vec<usize>>,
    folded: Vec<String>,
}

impl Menu {
    pub fn new(mut categories: Vec<Category>, products: Vec<Product>, hide_free: bool) -> Menu {
        let products: Vec<Product> = products.into_iter().filter(|p| !(hide_free && p.price.is_zero())).collect();
        let mut by_category: HashMap<i64, Vec<usize>> = HashMap::new();
        for (i, p) in products.iter().enumerate() {
            if let Some(c) = p.category_id {
                by_category.entry(c).or_default().push(i);
            }
        }
        // Empty categories only take room on the rail.
        categories.retain(|c| by_category.contains_key(&c.id));
        // The till's sort order first, then its own order (stable sort).
        categories.sort_by_key(|c| c.sort_order);
        let tones = categories
            .iter()
            .enumerate()
            .map(|(i, c)| {
                let own = c.colors.iter().find_map(|t| parse_hex(t));
                (c.id, own.unwrap_or_else(|| hex(TONES[i % TONES.len()])))
            })
            .collect();
        let folded = products.iter().map(|p| fold(&p.name)).collect();
        Menu { categories, products, tones, by_category, folded }
    }

    pub fn tone(&self, category: Option<i64>) -> Color {
        category.and_then(|c| self.tones.get(&c).copied()).unwrap_or_else(|| hex(0x5B6B7E))
    }

    pub fn count(&self, category: i64) -> usize {
        if category == ALL {
            return self.products.len();
        }
        self.by_category.get(&category).map_or(0, Vec::len)
    }

    pub fn product(&self, id: i64) -> Option<&Product> {
        self.products.iter().find(|p| p.id == id)
    }

    pub fn in_category(&self, category: i64) -> Vec<&Product> {
        if category == ALL {
            return self.products.iter().collect();
        }
        self.by_category.get(&category).map(|ix| ix.iter().map(|&i| &self.products[i]).collect()).unwrap_or_default()
    }

    /// Every word of the query must start a word of the name or appear in it.
    pub fn search(&self, query: &str) -> Vec<&Product> {
        let words: Vec<String> = fold(query).split_whitespace().map(str::to_string).collect();
        if words.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<(usize, &Product)> = self
            .products
            .iter()
            .zip(&self.folded)
            .filter(|(_, name)| words.iter().all(|w| name.contains(w.as_str())))
            .map(|(p, name)| {
                let starts = name.split_whitespace().any(|n| n.starts_with(words[0].as_str()));
                (if starts { 0 } else { 1 }, p)
            })
            .collect();
        hits.sort_by_key(|(rank, _)| *rank);
        hits.into_iter().map(|(_, p)| p).take(60).collect()
    }
}

/// Lowercase Latin without apostrophes; Cyrillic (Russian and Uzbek) is
/// transliterated, so either alphabet finds the same dish.
pub fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        let t: &str = match c {
            'а' => "a",
            'б' => "b",
            'в' => "v",
            'г' => "g",
            'д' => "d",
            'е' => "e",
            'ё' => "yo",
            'ж' => "j",
            'з' => "z",
            'и' => "i",
            'й' => "y",
            'к' => "k",
            'л' => "l",
            'м' => "m",
            'н' => "n",
            'о' => "o",
            'п' => "p",
            'р' => "r",
            'с' => "s",
            'т' => "t",
            'у' => "u",
            'ф' => "f",
            'х' => "h",
            'ц' => "ts",
            'ч' => "ch",
            'ш' => "sh",
            'щ' => "sh",
            'ъ' | 'ь' => "",
            'ы' => "i",
            'э' => "e",
            'ю' => "yu",
            'я' => "ya",
            'ў' => "o",
            'қ' => "q",
            'ғ' => "g",
            'ҳ' => "h",
            'ʻ' | '‘' | '’' | '\'' | '`' | 'ʼ' => "",
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push_str(t);
    }
    // Uzbek writes "xot-dog" where Russian writes "хот-дог": treat x as h.
    out.replace('x', "h")
}

/// A fitting icon for a category name, in Uzbek, Russian or English.
pub fn icon_for(name: &str, icons: &Icons) -> Image {
    let n = fold(name);
    // A bakery's bread before anything a cafe sells ("Non 1" is bread there).
    if crate::brand::flavour() == Some(crate::brand::Kit::Sultan)
        && let Some(icon) = bakery_icon(&n, icons)
    {
        return icon;
    }
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    if has(&["burger", "burg"]) {
        icons.get_beef()
    } else if has(&["pits", "pizz"]) {
        icons.get_pizza()
    } else if has(&["hot", "dog"]) {
        icons.get_flame()
    } else if has(&["lavash", "shaurm", "shawarm", "donar", "doner", "non "]) {
        icons.get_sandwich()
    } else if has(&["tovuq", "kuritsa", "chicken", "qanot", "krilya"]) {
        icons.get_drumstick()
    } else if has(&["sous", "sauce", "souse"]) {
        icons.get_soup()
    } else if has(&["choy", "chay", "tea", "kofe", "coffee", "kofe"]) {
        icons.get_coffee()
    } else if has(&["suv", "ichimlik", "napit", "drink", "sok", "cola", "kola"]) {
        icons.get_cup_soda()
    } else if has(&["kombo", "combo", "set", "nabor"]) {
        icons.get_package()
    } else if has(&["shirin", "desert", "dessert", "tort", "cake"]) {
        icons.get_cake_slice()
    } else if has(&["waffle", "vafl"]) {
        icons.get_cookie()
    } else if has(&["salat", "salad"]) {
        icons.get_salad()
    } else if has(&["bar", "kokteyl", "cocktail", "mohito", "mojito"]) {
        icons.get_wine()
    } else if has(&["muzqaymoq", "morojen", "ice"]) {
        icons.get_ice_cream_cone()
    } else if has(&["fri", "kartosh", "kartof"]) {
        icons.get_flame()
    } else {
        icons.get_utensils()
    }
}

/// Sultan Tandir's bakery goods: bread and somsa, sweets, milk, packets.
fn bakery_icon(n: &str, icons: &Icons) -> Option<Image> {
    let has = |words: &[&str]| words.iter().any(|w| n.contains(w));
    Some(if has(&["non", "nan", "patir", "somsa", "samsa", "ekmek", "simit", "bread"]) {
        icons.get_croissant()
    } else if has(&["pryanik", "korjik", "pechen", "kurabiye", "cookie"]) {
        icons.get_cookie()
    } else if has(&["malako", "moloko", "sut", "süt", "milk"]) {
        icons.get_milk()
    } else if has(&["qurt", "kurt"]) {
        icons.get_package()
    } else {
        return None;
    })
}

/// "Dilnoza Karimova" -> "DK"; "Burger" -> "BU".
pub fn initials(name: &str) -> String {
    let words: Vec<&str> = name.split_whitespace().collect();
    let out: String = match words.as_slice() {
        [] => String::new(),
        [one] => one.chars().take(2).collect(),
        [a, b, ..] => a.chars().take(1).chain(b.chars().take(1)).collect(),
    };
    out.to_uppercase()
}

#[cfg(test)]
mod tests {
    #[test]
    fn sizes_are_read_from_the_end_of_a_name() {
        assert_eq!(super::split_size("Pitsa margaritta katta"), Some(("Pitsa margaritta".into(), "Katta".into(), 30)));
        assert_eq!(super::split_size("pitsa burgerli kichik").map(|s| s.2), Some(10));
        assert_eq!(super::split_size("Micco 0.5 l"), Some(("Micco".into(), "0.5 l".into(), 500)));
        assert_eq!(super::split_size("Cola 1,5 l").map(|s| s.2), Some(1500));
        assert_eq!(super::split_size("Hot dog"), None);
        assert_eq!(super::split_size("Katta"), None);
        assert_eq!(super::capitalized("pitsa burgerli"), "Pitsa burgerli");
    }

    use super::*;
    use alpha_pos_core::Money;

    fn p(id: i64, name: &str, cat: i64, sum: i64) -> Product {
        Product { id, name: name.into(), category_id: Some(cat), price: Money::from_sum(sum), ..Product::default() }
    }

    #[test]
    fn both_alphabets_find_the_same_dish() {
        assert_eq!(fold("Бургер"), "burger");
        assert_eq!(fold("Qo‘ziqorinli"), "qoziqorinli");
        assert_eq!(fold("Чизбургер"), "chizburger");
        assert_eq!(fold("Hot-dog"), fold("Xot-dog"));
        assert_eq!(fold("Хот-дог"), "hot-dog");
        let menu = Menu::new(
            vec![Category { id: 3, name: "Burgerlar".into(), ..Category::default() }],
            vec![p(1, "Chizburger", 3, 36_000), p(2, "Burger", 3, 30_000), p(3, "Burger BONUS", 3, 0)],
            true,
        );
        let hits: Vec<i64> = menu.search("бургер").iter().map(|p| p.id).collect();
        assert_eq!(hits, vec![2, 1], "a word start ranks first; free gift products are hidden");
        assert!(menu.search("  ").is_empty());
    }

    #[test]
    fn empty_categories_are_dropped_and_colours_assigned() {
        let menu = Menu::new(
            vec![
                Category { id: 1, name: "Bo‘sh".into(), ..Category::default() },
                Category { id: 2, name: "Waffle".into(), colors: vec!["#36db33".into()], ..Category::default() },
            ],
            vec![p(1, "Waffle", 2, 20_000)],
            true,
        );
        assert_eq!(menu.categories.len(), 1);
        assert_eq!(menu.tone(Some(2)), hex(0x36DB33));
        assert_eq!(initials("Dilnoza Karimova"), "DK");
        assert_eq!(initials("Burger"), "BU");
    }
}

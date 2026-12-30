//! What grows on a farm, and when it's ready.

use crate::farm::{child, elements, number, split_words, text};
use roxmltree::Node;
use std::collections::BTreeMap;

/// Saves have only the ids of what crops give.
const NAMES: [(&str, &str); 49] = [
    ("16", "Wild Seeds"),
    ("24", "Parsnip"),
    ("90", "Cactus Fruit"),
    ("188", "Green Bean"),
    ("190", "Cauliflower"),
    ("192", "Potato"),
    ("248", "Garlic"),
    ("250", "Kale"),
    ("252", "Rhubarb"),
    ("254", "Melon"),
    ("256", "Tomato"),
    ("258", "Blueberry"),
    ("260", "Hot Pepper"),
    ("262", "Wheat"),
    ("264", "Radish"),
    ("266", "Red Cabbage"),
    ("268", "Starfruit"),
    ("270", "Corn"),
    ("271", "Rice"),
    ("272", "Eggplant"),
    ("274", "Artichoke"),
    ("276", "Pumpkin"),
    ("278", "Bok Choy"),
    ("280", "Yam"),
    ("282", "Cranberries"),
    ("284", "Beet"),
    ("300", "Amaranth"),
    ("304", "Hops"),
    ("376", "Poppy"),
    ("396", "Wild Seeds"),
    ("398", "Grape"),
    ("400", "Strawberry"),
    ("404", "Wild Seeds"),
    ("412", "Wild Seeds"),
    ("417", "Sweet Gem Berry"),
    ("421", "Sunflower"),
    ("433", "Coffee Bean"),
    ("454", "Ancient Fruit"),
    ("591", "Tulip"),
    ("593", "Summer Spangle"),
    ("595", "Fairy Rose"),
    ("597", "Blue Jazz"),
    ("771", "Fiber"),
    ("815", "Tea Leaves"),
    ("830", "Taro Root"),
    ("832", "Pineapple"),
    ("889", "Qi Fruit"),
    ("SummerSquash", "Summer Squash"),
    ("Powdermelon", "Powdermelon"),
];

/// Crops of one kind in one area.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Crop {
    pub name: String,
    pub area: String,
    pub count: usize,
    /// How many are ready in how many days if they're watered, the soonest
    /// first. 0 days means that they're ready now.
    pub ready: Vec<(u32, usize)>,
}

/// Mods name theirs like `Author.Mod_BlueRice`.
fn name(id: &str) -> String {
    if let Some((_, name)) = NAMES.iter().find(|(known, _)| *known == id) {
        return (*name).to_string();
    }
    if id.is_empty() || id.chars().all(|c| c.is_ascii_digit()) {
        return "Unknown crop".to_string();
    }
    let name = id.rsplit(['_', '.', '/']).find(|part| !part.is_empty());
    split_words(name.unwrap_or(id))
}

fn days_left(crop: Node) -> u32 {
    let phases = elements(child(crop, "phaseDays"));
    let phases: Vec<u32> = phases.filter_map(|p| p.text()?.parse().ok()).collect();
    let phase: usize = number(crop, "currentPhase").unwrap_or_default();
    let day: u32 = number(crop, "dayOfCurrentPhase").unwrap_or_default();
    // The last one is for when it's grown, and never ends.
    let growing = &phases[..phases.len().saturating_sub(1)];
    match growing.get(phase..) {
        Some(rest) if !rest.is_empty() => rest.iter().sum::<u32>().saturating_sub(day).max(1),
        // Those that grow back count down to the next harvest.
        _ if text(crop, "fullGrown") == Some("true") => day,
        _ => 0,
    }
}

#[derive(Default)]
pub(crate) struct Crops(BTreeMap<(String, String), BTreeMap<u32, usize>>);

impl Crops {
    pub fn add(&mut self, area: &str, crop: Node) {
        // Such as spring onions, which grow by themselves.
        let is_wild = text(crop, "forageCrop") == Some("true");
        if is_wild || text(crop, "dead") == Some("true") {
            return;
        }
        let name = name(text(crop, "indexOfHarvest").unwrap_or_default());
        let ready = self.0.entry((name, area.to_string())).or_default();
        *ready.entry(days_left(crop)).or_default() += 1;
    }

    /// What's ready first comes first.
    pub fn finish(self) -> Vec<Crop> {
        let crops = self.0.into_iter().map(|((name, area), ready)| Crop {
            name,
            area,
            count: ready.values().sum(),
            ready: ready.into_iter().collect(),
        });
        let mut crops: Vec<_> = crops.collect();
        crops.sort_by_key(|crop| crop.ready[0].0);
        crops
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use roxmltree::Document;

    fn left(phases: &[u32], phase: u32, day: u32, grown: bool) -> u32 {
        let phases: String = phases.iter().map(|p| format!("<int>{p}</int>")).collect();
        let xml = format!(
            "<crop><phaseDays>{phases}<int>99999</int></phaseDays><currentPhase>{phase}</currentPhase>\
             <dayOfCurrentPhase>{day}</dayOfCurrentPhase><fullGrown>{grown}</fullGrown></crop>"
        );
        days_left(Document::parse(&xml).unwrap().root_element())
    }

    #[test]
    fn counts_days_until_harvest() {
        assert_eq!(left(&[1, 1, 1, 3, 4], 4, 2, false), 2);
        assert_eq!(left(&[1, 2, 2, 1], 1, 1, false), 4);
        assert_eq!(left(&[1, 1, 1, 1], 0, 0, false), 4);
        assert_eq!(left(&[1, 1, 1, 1], 4, 1, false), 0, "grown");
        assert_eq!(left(&[1, 1], 2, 3, true), 3, "growing back");
        assert_eq!(left(&[1, 1], 2, 0, true), 0, "grown back");
        assert_eq!(left(&[], 5, 0, false), 0, "no phases");
    }

    #[test]
    fn names_crops() {
        assert_eq!(name("188"), "Green Bean");
        assert_eq!(name("Carrot"), "Carrot");
        assert_eq!(name("Someone.Crops_BlueRice"), "Blue Rice");
        assert_eq!(name("99999"), "Unknown crop");
        assert_eq!(name(""), "Unknown crop");
    }
}

//! What's inside a save: the farmer's progress, and where everything is.

use roxmltree::{Document, Node};
use std::{
    cmp::Reverse,
    collections::{BTreeMap, HashSet},
};

const XSI: &str = "http://www.w3.org/2001/XMLSchema-instance";
const POINTS_PER_HEART: u64 = 250;
/// The normal mines end here, and the game keeps counting in the Skull Cavern.
const MINES_BOTTOM: u64 = 120;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Farm {
    pub money: u64,
    pub earned: u64,
    pub items_shipped: u64,
    pub days_played: u64,
    /// Names and levels.
    pub skills: Vec<(&'static str, u64)>,
    /// The best friends come first.
    pub friends: Vec<Friend>,
    pub house_upgrades: u64,
    pub crops: usize,
    pub animals: usize,
    pub pets: Vec<String>,
    /// `None` if the farmer joined Joja instead.
    pub community_rooms: Option<usize>,
    pub deepest: Depth,
    pub kinds_of_fish: usize,
    pub donations: usize,
    pub quests: Vec<String>,
    /// Ordered by name.
    pub items: Vec<Item>,
    pub containers: Vec<Container>,
    /// Outside on the farm.
    pub buildings: Vec<Building>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Friend {
    pub name: String,
    pub hearts: u64,
    pub is_married: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Depth {
    Mines(u64),
    SkullCavern(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub name: String,
    pub count: u64,
    /// Indexes of [`Farm::containers`], with how many are in each.
    pub places: Vec<(usize, u64)>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Container {
    Backpack,
    Fridge {
        area: String,
    },
    Chest {
        area: String,
        /// In tiles from the area's top left.
        x: i32,
        y: i32,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Building {
    pub name: String,
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

fn child<'a>(node: Node<'a, 'a>, name: &str) -> Option<Node<'a, 'a>> {
    node.children().find(|child| child.has_tag_name(name))
}

fn path<'a>(node: Node<'a, 'a>, names: &[&str]) -> Option<Node<'a, 'a>> {
    names.iter().try_fold(node, |node, name| child(node, name))
}

fn text<'a>(node: Node<'a, 'a>, name: &str) -> Option<&'a str> {
    let text = child(node, name)?.text()?.trim();
    (!text.is_empty()).then_some(text)
}

fn number<T: std::str::FromStr>(node: Node, name: &str) -> Option<T> {
    text(node, name)?.parse().ok()
}

fn elements<'a>(node: Option<Node<'a, 'a>>) -> impl Iterator<Item = Node<'a, 'a>> {
    let children = node.into_iter().flat_map(|node| node.children());
    children.filter(Node::is_element)
}

/// The game's names for places are written like "FarmHouse".
fn area_name(name: &str) -> String {
    if name == "FarmHouse" {
        return "Farmhouse".to_string();
    }
    let mut result = String::new();
    let mut previous = ' ';
    for c in name.chars() {
        if c.is_uppercase() && previous.is_lowercase() {
            result.push(' ');
        }
        result.push(if c == '_' { ' ' } else { c });
        previous = c;
    }
    result
}

#[derive(Default)]
struct Inventory {
    containers: Vec<Container>,
    items: BTreeMap<String, Vec<(usize, u64)>>,
}

impl Inventory {
    fn add(&mut self, container: Container, items: Option<Node>) {
        let index = self.containers.len();
        self.containers.push(container);
        for item in elements(items) {
            // Empty slots have nothing in them.
            let Some(name) = text(item, "name") else {
                continue;
            };
            let count = number(item, "stack").or_else(|| number(item, "Stack"));
            let count = count.unwrap_or(1).max(1);
            let places = self.items.entry(name.to_string()).or_default();
            match places.last_mut() {
                Some((last, total)) if *last == index => *total += count,
                _ => places.push((index, count)),
            }
        }
    }

    fn add_area(&mut self, location: Node, area: &str) {
        for entry in elements(child(location, "objects")) {
            let Some(object) = path(entry, &["value", "Object"]) else {
                continue;
            };
            let Some(tile) = child(object, "tileLocation") else {
                continue;
            };
            if object.attribute((XSI, "type")) == Some("Chest") {
                let chest = Container::Chest {
                    area: area.to_string(),
                    x: number(tile, "X").unwrap_or_default(),
                    y: number(tile, "Y").unwrap_or_default(),
                };
                self.add(chest, child(object, "items"));
            }
        }
        let fridge = child(location, "fridge").and_then(|fridge| child(fridge, "items"));
        if elements(fridge).next().is_some() {
            let area = area.to_string();
            self.add(Container::Fridge { area }, fridge);
        }
    }
}

impl Farm {
    /// Returns `None` if it isn't a save.
    pub(crate) fn parse(xml: &str) -> Option<Self> {
        let document = Document::parse(xml.trim_start_matches('\u{feff}')).ok()?;
        let save = document.root_element();
        let player = child(save, "player")?;
        let list = |name| elements(child(player, name));
        let level = |name| number(player, name).unwrap_or_default();

        let stats = child(player, "stats");
        let stat = |name: &str| {
            let mut entries = elements(stats.and_then(|stats| child(stats, "Values")));
            let is_named = |entry: &Node| {
                child(*entry, "key").and_then(|key| text(key, "string")) == Some(name)
            };
            match entries.find(is_named) {
                Some(entry) => child(entry, "value").and_then(|v| number(v, "unsignedInt")),
                // Before version 1.6 of the game.
                None => stats.and_then(|stats| number(stats, name)),
            }
            .unwrap_or_default()
        };

        let mut friends: Vec<_> = list("friendshipData")
            .filter_map(|entry| {
                let friendship = path(entry, &["value", "Friendship"])?;
                let points: u64 = number(friendship, "Points")?;
                let friend = Friend {
                    name: text(child(entry, "key")?, "string")?.to_string(),
                    hearts: points / POINTS_PER_HEART,
                    is_married: text(friendship, "Status") == Some("Married"),
                };
                Some((points, friend))
            })
            .collect();
        friends.sort_by_key(|(points, friend)| (Reverse(friend.is_married), Reverse(*points)));

        let mut inventory = Inventory::default();
        inventory.add(Container::Backpack, child(player, "items"));
        let (mut buildings, mut pets) = (vec![], vec![]);
        let mut numbers = BTreeMap::new();
        let (mut crops, mut rooms, mut donations) = (0, 0, 0);
        for location in elements(child(save, "locations")) {
            let Some(name) = text(location, "name") else {
                continue;
            };
            inventory.add_area(location, &area_name(name));
            crops += elements(child(location, "terrainFeatures"))
                .filter_map(|entry| path(entry, &["value", "TerrainFeature", "crop"]))
                .filter(|crop| text(*crop, "dead") != Some("true"))
                .filter(|crop| text(*crop, "forageCrop") != Some("true"))
                .count();
            pets.extend(
                elements(child(location, "characters"))
                    .filter(|character| {
                        let kind = character.attribute((XSI, "type"));
                        matches!(kind, Some("Pet" | "Cat" | "Dog"))
                    })
                    .filter_map(|pet| Some(text(pet, "name")?.to_string())),
            );
            match name {
                "CommunityCenter" => {
                    let areas = elements(child(location, "areasComplete"));
                    rooms = areas.filter(|area| area.text() == Some("true")).count();
                }
                "ArchaeologyHouse" => {
                    donations = elements(child(location, "museumPieces")).count();
                }
                _ => {}
            }
            for building in elements(child(location, "buildings")) {
                let Some(kind) = text(building, "buildingType") else {
                    continue;
                };
                if let Some(indoors) = child(building, "indoors") {
                    let number = numbers.entry(kind).or_insert(0);
                    *number += 1;
                    match *number {
                        1 => inventory.add_area(indoors, kind),
                        n => inventory.add_area(indoors, &format!("{kind} {n}")),
                    }
                }
                if name == "Farm" {
                    buildings.push(Building {
                        name: kind.to_string(),
                        x: number(building, "tileX").unwrap_or_default(),
                        y: number(building, "tileY").unwrap_or_default(),
                        width: number(building, "tilesWide").unwrap_or(1),
                        height: number(building, "tilesHigh").unwrap_or(1),
                    });
                }
            }
        }

        // The game writes some of them twice.
        let animals = save.descendants().filter(|n| n.has_tag_name("FarmAnimal"));
        let animals: HashSet<_> = animals.filter_map(|animal| text(animal, "myID")).collect();
        let joined_joja = list("mailReceived").any(|mail| mail.text() == Some("JojaMember"));
        let deepest = level("deepestMineLevel");
        let quests = list("questLog").filter_map(|quest| {
            let title = text(quest, "_questTitle").or_else(|| text(quest, "questTitle"));
            Some(title?.to_string())
        });

        Some(Self {
            money: level("money"),
            earned: level("totalMoneyEarned"),
            items_shipped: stat("itemsShipped"),
            days_played: stat("daysPlayed"),
            skills: vec![
                ("Farming", level("farmingLevel")),
                ("Mining", level("miningLevel")),
                ("Foraging", level("foragingLevel")),
                ("Fishing", level("fishingLevel")),
                ("Combat", level("combatLevel")),
            ],
            friends: friends.into_iter().map(|(_, friend)| friend).collect(),
            house_upgrades: level("houseUpgradeLevel"),
            crops,
            animals: animals.len(),
            pets,
            community_rooms: (!joined_joja).then_some(rooms),
            deepest: if deepest > MINES_BOTTOM {
                Depth::SkullCavern(deepest - MINES_BOTTOM)
            } else {
                Depth::Mines(deepest)
            },
            kinds_of_fish: list("fishCaught").count(),
            donations,
            quests: quests.collect(),
            items: inventory
                .items
                .into_iter()
                .map(|(name, places)| Item {
                    name,
                    count: places.iter().map(|(_, count)| count).sum(),
                    places,
                })
                .collect(),
            containers: inventory.containers,
            buildings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SAVE: &str = r#"<?xml version="1.0"?>
<SaveGame xmlns:xsi="http://www.w3.org/2001/XMLSchema-instance">
  <player>
    <name>Robin</name><money>500</money><totalMoneyEarned>900</totalMoneyEarned>
    <farmingLevel>3</farmingLevel><deepestMineLevel>165</deepestMineLevel>
    <items>
      <Item><name>Gold Ore</name><stack>5</stack></Item>
      <Item xsi:nil="true" />
      <Item><name>Axe</name></Item>
      <Item><name>Gold Ore</name><stack>2</stack></Item>
    </items>
    <stats><Values><item><key><string>daysPlayed</string></key>
      <value><unsignedInt>12</unsignedInt></value></item></Values>
      <itemsShipped>7</itemsShipped></stats>
    <friendshipData>
      <item><key><string>Shane</string></key>
        <value><Friendship><Points>2600</Points><Status>Friendly</Status></Friendship></value></item>
      <item><key><string>Leah</string></key>
        <value><Friendship><Points>2499</Points><Status>Married</Status></Friendship></value></item>
    </friendshipData>
    <questLog><Quest><_questTitle>Fresh Fruit</_questTitle></Quest></questLog>
  </player>
  <locations>
    <GameLocation><name>Farm</name>
      <objects><item><value><Object xsi:type="Chest"><name>Chest</name>
        <tileLocation><X>58</X><Y>12</Y></tileLocation>
        <items><Item><name>Gold Ore</name><stack>100</stack></Item></items></Object></value></item>
        <item><value><Object><name>Weeds</name></Object></value></item></objects>
      <terrainFeatures>
        <item><value><TerrainFeature><crop><dead>false</dead></crop></TerrainFeature></value></item>
        <item><value><TerrainFeature><crop><dead>true</dead></crop></TerrainFeature></value></item>
      </terrainFeatures>
      <buildings><Building><buildingType>Big Shed</buildingType><tileX>4</tileX><tileY>5</tileY>
        <tilesWide>7</tilesWide><tilesHigh>3</tilesHigh>
        <indoors><animals><FarmAnimal><myID>1</myID></FarmAnimal></animals>
          <Animals><FarmAnimal><myID>1</myID></FarmAnimal></Animals>
          <objects><item><value><Object xsi:type="Chest">
            <tileLocation><X>1</X><Y>2</Y></tileLocation>
            <items><Item><name>Wood</name><stack>9</stack></Item></items></Object></value></item></objects>
        </indoors></Building></buildings>
    </GameLocation>
    <GameLocation><name>FarmHouse</name>
      <characters><NPC xsi:type="Pet"><name>Misu</name></NPC></characters>
      <fridge><items><Item><name>Milk</name><stack>1</stack></Item></items></fridge>
    </GameLocation>
    <GameLocation><name>CommunityCenter</name>
      <areasComplete><boolean>true</boolean><boolean>false</boolean></areasComplete></GameLocation>
  </locations>
</SaveGame>"#;

    #[test]
    fn finds_every_item() {
        let farm = Farm::parse(SAVE).unwrap();
        let chest = |area: &str, x, y| Container::Chest {
            area: area.into(),
            x,
            y,
        };
        let fridge = Container::Fridge {
            area: "Farmhouse".into(),
        };
        assert_eq!(
            farm.containers,
            [
                Container::Backpack,
                chest("Farm", 58, 12),
                chest("Big Shed", 1, 2),
                fridge
            ]
        );
        let items: Vec<_> = farm.items.iter().map(|i| (&*i.name, i.count)).collect();
        assert_eq!(
            items,
            [("Axe", 1), ("Gold Ore", 107), ("Milk", 1), ("Wood", 9)]
        );
        assert_eq!(farm.items[1].places, [(0, 7), (1, 100)]);
    }

    #[test]
    fn sums_up_progress() {
        let farm = Farm::parse(SAVE).unwrap();
        assert_eq!((farm.money, farm.earned), (500, 900));
        assert_eq!((farm.days_played, farm.items_shipped), (12, 7));
        assert_eq!(farm.skills[0], ("Farming", 3));
        assert_eq!(farm.deepest, Depth::SkullCavern(45));
        assert_eq!((farm.crops, farm.animals), (1, 1));
        assert_eq!(farm.pets, ["Misu"]);
        assert_eq!(farm.community_rooms, Some(1));
        assert_eq!(farm.quests, ["Fresh Fruit"]);
        assert_eq!(farm.buildings[0].name, "Big Shed");
        let friends: Vec<_> = farm.friends.iter().map(|f| (&*f.name, f.hearts)).collect();
        assert_eq!(friends, [("Leah", 9), ("Shane", 10)], "the spouse is first");
        assert_eq!(Farm::parse("<Farmer />"), None);
        assert_eq!(Farm::parse("{"), None);
    }

    #[test]
    fn splits_names_of_areas() {
        assert_eq!(area_name("IslandWest"), "Island West");
        assert_eq!(area_name("BathHouse_Pool"), "Bath House Pool");
        assert_eq!(area_name("FarmHouse"), "Farmhouse");
    }
}

use crate::{
    AppState,
    util::counted,
    views::{
        mod_screen::Icon,
        saves_screen::{BackupRow, Farms, name, summary, with_commas},
    },
};
use dioxus::prelude::*;
use sprout_core::{Container, Depth, Farm, Item, Save};
use std::collections::BTreeMap;

/// More would only slow the window down. Searching finds the rest.
const MAX_ROWS: usize = 200;
/// How much of the farm to show around the chests, in tiles.
const MARGIN: i32 = 2;

#[derive(Clone, Copy, PartialEq)]
enum Section {
    Overview,
    Items,
    Backups,
}

/// Everything about one save.
#[component]
pub fn FarmView(farms: Farms, save: Save, on_close: EventHandler<()>) -> Element {
    let state = use_context::<AppState>();
    let mut section = use_signal(|| {
        if save.exists {
            Section::Overview
        } else {
            Section::Backups
        }
    });
    let id = save.id.clone();
    let farm = use_resource(move || {
        // Reads it again whenever the list is refreshed.
        farms.saves.read();
        let id = id.clone();
        async move {
            let saves = Farms::open(state)?;
            let work = move || saves.farm(&id).map_err(|e| e.to_string());
            let result = tokio::task::spawn_blocking(work).await;
            Some(result.unwrap_or_else(|e| Err(e.to_string())))
        }
    });
    let farm = farm.read();
    let id = save.id.clone();

    rsx! {
        div {
            class: "flex flex-row items-center gap-3",
            button {
                class: "btn btn-sm h-9 btn-quiet",
                onclick: move |_| on_close.call(()),
                Icon { name: "arrow_back" }
                "All Farms"
            }
            h2 { class: "text-2xl font-medium text-base-content truncate", "{name(&save)}" }
            p {
                class: "flex-1 min-w-0 mt-1 text-sm text-base-content/60 truncate",
                if let Some(details) = &save.details {
                    {summary(details)}
                }
            }
            if save.exists {
                button {
                    class: "btn btn-sm h-9 btn-tint tint-primary",
                    disabled: state.is_busy(),
                    onclick: move |_| farms.back_up(state, vec![id.clone()]),
                    Icon { name: "archive" }
                    "Back Up"
                }
            }
        }
        div {
            class: "section-tabs",
            role: "tablist",
            for (label, this) in [
                ("Overview", Section::Overview),
                ("Items", Section::Items),
                ("Backups", Section::Backups),
            ] {
                button {
                    role: "tab",
                    "aria-selected": section() == this,
                    // Only the backups are left of a deleted save.
                    disabled: !save.exists && this != Section::Backups,
                    onclick: move |_| section.set(this),
                    "{label}"
                }
            }
        }
        match (section(), farm.as_ref()) {
            (Section::Backups, _) => rsx! {
                Backups { farms, save: save.clone() }
            },
            (_, None | Some(None)) => rsx! {
                div { class: "flex-1" }
            },
            (_, Some(Some(Err(message)))) => rsx! {
                p { class: "flex-1 p-8 text-center caution break-words", "{message}" }
            },
            (Section::Overview, Some(Some(Ok(farm)))) => rsx! {
                Overview { farm: farm.clone() }
            },
            (Section::Items, Some(Some(Ok(farm)))) => rsx! {
                Items { farm: farm.clone() }
            },
        }
    }
}

#[component]
fn Backups(farms: Farms, save: Save) -> Element {
    rsx! {
        div {
            class: "frame flex-1 min-h-0 overflow-y-auto px-5 py-2 text-sm bg-base-300 rounded-box border border-base-content/20",
            if save.backups.is_empty() {
                p { class: "p-8 text-center text-base-content/60", "No backups yet" }
            }
            ul {
                for backup in save.backups.clone() {
                    BackupRow {
                        key: "{backup.created:?}{backup.is_automatic}",
                        farms,
                        save: save.clone(),
                        backup,
                    }
                }
            }
        }
    }
}

#[component]
fn Card(title: &'static str, children: Element) -> Element {
    rsx! {
        section {
            class: "frame px-4 py-3 text-sm bg-base-300 rounded-box border border-base-content/20",
            h3 { class: "mb-2 text-base font-medium text-base-content", "{title}" }
            {children}
        }
    }
}

#[component]
fn Fact(label: &'static str, value: String) -> Element {
    rsx! {
        div {
            class: "flex flex-row gap-3 py-0.5",
            span { class: "flex-1 text-base-content/60 whitespace-nowrap", "{label}" }
            span { class: "text-base-content truncate", "{value}" }
        }
    }
}

#[component]
fn Overview(farm: Farm) -> Element {
    let house = match farm.house_upgrades {
        0 => "Not upgraded".to_string(),
        1 => "Upgraded once".to_string(),
        2 => "Upgraded twice".to_string(),
        n => format!("Upgraded {n} times"),
    };
    let rooms = match farm.community_rooms {
        Some(rooms) => format!("{rooms} of 6 rooms"),
        None => "Joined Joja".to_string(),
    };
    let deepest = match farm.deepest {
        Depth::Mines(0) => "Not yet".to_string(),
        Depth::Mines(level) => format!("Level {level}"),
        Depth::SkullCavern(level) => format!("Skull Cavern {level}"),
    };
    let pets = match farm.pets.is_empty() {
        true => "None".to_string(),
        false => farm.pets.join(", "),
    };
    // Everyone the farmer has met is in there.
    let friends = farm.friends.iter().filter(|f| f.hearts > 0 || f.is_married);
    let friends: Vec<_> = friends.collect();
    let more_friends = friends.len().saturating_sub(4);
    let more_quests = farm.quests.len().saturating_sub(4);

    rsx! {
        div {
            class: "flex-1 min-h-0 overflow-y-auto",
            div {
                class: "grid grid-cols-3 gap-3",
                Card {
                    title: "Money",
                    Fact { label: "Now", value: format!("{}g", with_commas(farm.money)) }
                    Fact { label: "Earned in total", value: format!("{}g", with_commas(farm.earned)) }
                    Fact { label: "Items shipped", value: with_commas(farm.items_shipped) }
                    Fact { label: "Days played", value: with_commas(farm.days_played) }
                }
                Card {
                    title: "Skills",
                    for (skill, level) in farm.skills.iter().copied() {
                        div {
                            class: "flex flex-row items-center py-0.5",
                            span { class: "w-20 text-base-content/60", "{skill}" }
                            span {
                                class: "pips",
                                "aria-hidden": true,
                                for i in 0..10 {
                                    span { class: if i < level { "filled" } }
                                }
                            }
                            span { class: "ml-auto text-base-content", "{level}" }
                        }
                    }
                }
                Card {
                    title: "Friends",
                    if friends.is_empty() {
                        p { class: "text-base-content/60", "No hearts with anyone yet" }
                    }
                    for friend in friends.iter().take(4) {
                        div {
                            class: "flex flex-row items-center gap-2 py-0.5",
                            title: if friend.is_married { "Married" },
                            span { class: "flex-1 min-w-0 truncate text-base-content", "{friend.name}" }
                            span {
                                class: "hearts",
                                "aria-label": "{counted(friend.hearts, \"heart\")}",
                                {"♥".repeat(friend.hearts.min(14) as usize)}
                                span { class: "opacity-20", {"♥".repeat(10_usize.saturating_sub(friend.hearts as usize))} }
                            }
                        }
                    }
                    if more_friends > 0 {
                        p { class: "mt-1 text-base-content/60", "and {more_friends} more" }
                    }
                }
                Card {
                    title: "Farm",
                    Fact { label: "House", value: house }
                    Fact { label: "Crops", value: with_commas(farm.crops as u64) }
                    Fact { label: "Animals", value: with_commas(farm.animals as u64) }
                    Fact { label: "Pets", value: pets }
                }
                Card {
                    title: "Progress",
                    Fact { label: "Community Center", value: rooms }
                    Fact { label: "Deepest in the mines", value: deepest }
                    Fact { label: "Kinds of fish caught", value: farm.kinds_of_fish.to_string() }
                    Fact { label: "Given to the museum", value: farm.donations.to_string() }
                }
                Card {
                    title: "Open quests",
                    if farm.quests.is_empty() {
                        p { class: "text-base-content/60", "None" }
                    }
                    for quest in farm.quests.iter().take(4) {
                        p { class: "py-0.5 truncate text-base-content", "{quest}" }
                    }
                    if more_quests > 0 {
                        p { class: "mt-1 text-base-content/60", "and {more_quests} more" }
                    }
                }
            }
        }
    }
}

/// How many chests have the item in each area.
fn chests_by_area(farm: &Farm, item: &Item) -> BTreeMap<String, u64> {
    let mut areas = BTreeMap::new();
    for (index, _) in &item.places {
        if let Container::Chest { area, .. } = &farm.containers[*index] {
            *areas.entry(area.clone()).or_default() += 1;
        }
    }
    areas
}

/// Such as "Backpack, Farm (2 chests)".
fn places(farm: &Farm, item: &Item) -> String {
    let containers = item
        .places
        .iter()
        .map(|(index, _)| &farm.containers[*index]);
    let mut parts: Vec<_> = containers
        .filter_map(|container| match container {
            Container::Backpack => Some("Backpack".to_string()),
            Container::Fridge { area } => Some(format!("{area} fridge")),
            Container::Chest { .. } => None,
        })
        .collect();
    let areas = chests_by_area(farm, item).into_iter();
    parts.extend(areas.map(|(area, count)| format!("{area} ({})", counted(count, "chest"))));
    parts.join(", ")
}

/// Every item in the farmer's backpack and chests.
#[component]
fn Items(farm: Farm) -> Element {
    let mut search = use_signal(String::new);
    let mut open = use_signal(|| None::<String>);
    let wanted = search.read().trim().to_lowercase();
    let found = farm.items.iter();
    let found = found.filter(|item| item.name.to_lowercase().contains(&wanted));
    let mut found: Vec<_> = found.collect();
    // The most first. This keeps equal ones in the order of their names.
    found.sort_by_key(|item| std::cmp::Reverse(item.count));
    let hidden = found.len().saturating_sub(MAX_ROWS);
    let chests = farm.containers.iter();
    let chests = chests.filter(|c| matches!(c, Container::Chest { .. }));
    let chests = counted(chests.count() as u64, "chest");

    let rows = found.iter().take(MAX_ROWS).enumerate().map(|(i, item)| {
        let name = item.name.clone();
        let is_open = open.read().as_ref() == Some(&item.name);
        let areas: Vec<_> = chests_by_area(&farm, item).into_keys().collect();
        let has_map = !areas.is_empty();
        let arrow = if is_open { "expand_less" } else { "expand_more" };
        let stripe = if i % 2 == 1 { "bg-base-200" } else { "" };
        let pointer = if has_map { "cursor-pointer hover:bg-base-100" } else { "" };
        rsx! {
            tr {
                key: "{item.name}",
                class: "{stripe} {pointer}",
                onclick: move |_| {
                    if has_map {
                        open.set((!is_open).then(|| name.clone()));
                    }
                },
                td { class: "text-base-content", "{item.name}" }
                td { class: "font-semibold text-base-content", {with_commas(item.count)} }
                td { class: "text-base-content/70", {places(&farm, item)} }
                td {
                    class: "w-1",
                    if has_map {
                        button {
                            class: "btn btn-ghost btn-xs btn-square",
                            title: "Show which chest",
                            "aria-label": "Show which chest has {item.name}",
                            "aria-expanded": is_open,
                            Icon { name: arrow }
                        }
                    }
                }
            }
            if is_open {
                tr {
                    td {
                        colspan: 4,
                        div {
                            class: "flex flex-row flex-wrap gap-6",
                            for area in areas {
                                ChestMap { key: "{area}", farm: farm.clone(), item: (*item).clone(), area }
                            }
                        }
                    }
                }
            }
        }
    });

    rsx! {
        div {
            class: "flex flex-row items-center gap-3",
            label {
                class: "input h-9 w-80",
                Icon { name: "search" }
                input {
                    r#type: "search",
                    placeholder: "Find an item",
                    "aria-label": "Find an item",
                    value: "{search}",
                    oninput: move |evt| search.set(evt.value()),
                }
            }
            p { class: "text-sm text-base-content/60", "In the backpack and {chests}. Click an item to see which chest it's in." }
        }
        div {
            class: "frame flex-1 min-h-0 overflow-y-auto bg-base-300 rounded-box border border-base-content/20",
            table {
                class: "table table-pin-rows",
                thead {
                    tr {
                        class: "bg-base-300",
                        th { "Item" }
                        th { "How many" }
                        th { "Where" }
                        th {}
                    }
                }
                tbody { {rows} }
            }
            if found.is_empty() {
                p { class: "p-8 text-center text-base-content/60", "Nothing found" }
            }
            if hidden > 0 {
                p { class: "p-4 text-center text-sm text-base-content/60", "and {hidden} more. Search to find them." }
            }
        }
    }
}

/// Part of an area, in tiles.
#[derive(Debug, PartialEq)]
struct Frame {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

/// Fits all of these, given by their corners.
fn frame(corners: &[(i32, i32)]) -> Frame {
    let range = |values: Vec<i32>| {
        let min = values.iter().min().copied().unwrap_or_default() - MARGIN;
        (
            min,
            values.iter().max().copied().unwrap_or_default() + MARGIN - min,
        )
    };
    let (x, width) = range(corners.iter().map(|corner| corner.0).collect());
    let (y, height) = range(corners.iter().map(|corner| corner.1).collect());
    Frame {
        x,
        y,
        width,
        height,
    }
}

/// Shows where the chests of an area are, and lights up those with the item.
#[component]
fn ChestMap(farm: Farm, item: Item, area: String) -> Element {
    let chests: Vec<_> = farm
        .containers
        .iter()
        .enumerate()
        .filter_map(|(index, container)| match container {
            Container::Chest { area: a, x, y } if *a == area => {
                let has = item.places.iter().find(|(place, _)| *place == index);
                Some((*x, *y, has.map(|(_, count)| *count)))
            }
            _ => None,
        })
        .collect();
    let buildings = match area.as_str() {
        "Farm" => farm.buildings.clone(),
        _ => vec![],
    };

    let mut corners: Vec<_> = chests.iter().map(|(x, y, _)| (*x, *y)).collect();
    corners.extend(chests.iter().map(|(x, y, _)| (x + 1, y + 1)));
    // Something to go by.
    if let Some(house) = buildings.iter().find(|b| b.name == "Farmhouse") {
        corners.push((house.x, house.y));
        corners.push((house.x + house.width, house.y + house.height));
    }
    let view = frame(&corners);
    let scale = (f64::from(800) / f64::from(view.width)).min(170.0 / f64::from(view.height));
    let scale = scale.min(18.0);
    let (width, height) = (
        f64::from(view.width) * scale,
        f64::from(view.height) * scale,
    );

    rsx! {
        figure {
            figcaption { class: "mb-1 text-sm text-base-content/60", "{area}" }
            svg {
                class: "chest-map",
                width: "{width}",
                height: "{height}",
                view_box: "{view.x} {view.y} {view.width} {view.height}",
                for building in buildings {
                    rect {
                        class: "building",
                        x: "{building.x}",
                        y: "{building.y}",
                        width: "{building.width}",
                        height: "{building.height}",
                    }
                    text {
                        x: "{f64::from(building.x) + f64::from(building.width) / 2.0}",
                        y: "{f64::from(building.y) + f64::from(building.height) / 2.0}",
                        if building.width > 4 { "{building.name}" }
                    }
                }
                for (x, y, has) in chests {
                    rect {
                        class: if has.is_some() { "chest lit" } else { "chest" },
                        x: "{f64::from(x) + 0.08}",
                        y: "{f64::from(y) + 0.08}",
                        width: "0.84",
                        height: "0.84",
                        if let Some(count) = has {
                            title { "{count} here" }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_what_matters() {
        let view = frame(&[(58, 12), (59, 13), (41, 11), (50, 16)]);
        let expected = Frame {
            x: 39,
            y: 9,
            width: 22,
            height: 9,
        };
        assert_eq!(view, expected);
    }
}

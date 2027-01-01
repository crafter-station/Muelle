//! What the launcher shows while it is open.

use crate::categories::Category;
use crate::launchpad::{self, Apps, SEARCH_TOP, Screen, Slot};
use crate::search::Entry;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Held {
    /// The button is down on it.
    Pressed,
    /// Its menu is open.
    Open,
    /// Let go, on its way back.
    Dropping,
}

/// How long a let go icon takes to settle back.
pub const DROP_MS: u32 = 220;
/// How long the button is held on an item before its menu opens.
pub const HOLD_MS: u32 = 450;

pub struct Launch {
    /// The screen's size, in device independent pixels.
    pub width: f32,
    pub height: f32,
    pub pinned: Vec<Entry>,
    /// New apps and files opened lately, each with its second line.
    pub recommended: Vec<(Entry, String)>,
    pub apps: Vec<Entry>,
    /// The apps by category, as places in `apps`. Empty where Start does not
    /// show them so, and the apps go one by one.
    pub groups: Vec<(Category, Vec<usize>)>,
    /// The category being looked into, and the page it was opened from.
    pub inside: Option<(Category, usize)>,
    /// The search field has been clicked: the search bar is in its place.
    pub searching: bool,
    pub page: usize,
    pub selected: Option<Slot>,
    pub user: String,
    /// Hidden apps are listed, to bring them back.
    pub show_hidden: bool,
    /// Whether the "Pinned" section is shown.
    pub show_pinned: bool,
    /// Whether the "Recommended" section is shown.
    pub show_recommended: bool,
    /// The app whose icon is off its place on the grid.
    pub hold: Option<(Slot, Held)>,
}

impl Launch {
    pub fn screen(&self) -> Screen {
        let (width, height) = (self.width, self.height);
        if let Some(apps) = self.inside() {
            let apps = Apps::List(apps.len());
            let mut screen = launchpad::screen(width, height, 0, 0, apps, self.page);
            if let Some(&(_, area)) = screen.headings.first() {
                screen.cells.push((Slot::Back, area));
            }
            return screen;
        }
        let sizes: Vec<usize> = self.groups.iter().map(|(_, apps)| apps.len()).collect();
        let apps = if sizes.is_empty() {
            Apps::List(self.apps.len())
        } else {
            Apps::Cards(&sizes)
        };
        let pinned = if self.show_pinned {
            self.pinned.len()
        } else {
            0
        };
        let recommended = if self.show_recommended {
            self.recommended.len()
        } else {
            0
        };
        launchpad::screen(width, height, pinned, recommended, apps, self.page)
    }

    /// The apps of the category being looked into, as places in `apps`.
    fn inside(&self) -> Option<&[usize]> {
        let (category, _) = self.inside?;
        self.groups
            .iter()
            .find(|(known, _)| *known == category)
            .map(|(_, apps)| apps.as_slice())
    }

    /// Looks into the category at `index`.
    pub fn look_into(&mut self, index: usize) {
        if let Some(&(category, _)) = self.groups.get(index) {
            self.inside = Some((category, self.page));
            self.page = 0;
            self.selected = None;
            self.hold = None;
        }
    }

    /// Goes back to all the categories. `false` if they are on screen.
    pub fn look_out(&mut self) -> bool {
        let Some((_, page)) = self.inside.take() else {
            return false;
        };
        self.page = page;
        self.turn(0);
        true
    }

    /// Where the results panel of a search goes.
    pub fn panel_origin(&self, panel_width: f32) -> (f32, f32) {
        ((self.width - panel_width) / 2.0, SEARCH_TOP - 8.0)
    }

    pub fn entry(&self, slot: Slot) -> Option<&Entry> {
        match slot {
            Slot::Pinned(i) => self.pinned.get(i),
            Slot::Recommended(i) => self.recommended.get(i).map(|(entry, _)| entry),
            Slot::App(i) => match self.inside() {
                Some(apps) => self.apps.get(*apps.get(i)?),
                None => self.apps.get(i),
            },
            Slot::Preview(group, i) => self.apps.get(*self.groups.get(group)?.1.get(i)?),
            _ => None,
        }
    }

    pub fn turn(&mut self, pages: isize) {
        let last = self.screen().pages.saturating_sub(1);
        self.page = self.page.saturating_add_signed(pages).min(last);
        self.selected = None;
        self.hold = None;
    }

    /// Lets go of the icon whose menu has closed, or which was `released`
    /// before one opened. `true` if it now has to settle back.
    pub fn let_go(&mut self, released: bool, menu_open: bool) -> bool {
        let Some((slot, held)) = self.hold else {
            return false;
        };
        let closed = held == Held::Open && !menu_open;
        if !closed && !(released && held == Held::Pressed) {
            return false;
        }
        self.hold = Some((slot, Held::Dropping));
        // No highlight appears around it until the pointer moves again.
        self.selected = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launchpad::Heading;
    use crate::search::Kind;

    fn app(name: &str) -> Entry {
        Entry::new(Kind::App, name, name)
    }

    fn launch(show_pinned: bool, show_recommended: bool) -> Launch {
        Launch {
            width: 1536.0,
            height: 863.0,
            pinned: (0..4).map(|i| app(&format!("Pinned {i}"))).collect(),
            recommended: vec![
                (app("New app"), "Recently added".to_string()),
                (app("New file"), "Yesterday".to_string()),
            ],
            apps: (0..20).map(|i| app(&format!("App {i}"))).collect(),
            groups: Vec::new(),
            inside: None,
            searching: false,
            page: 0,
            selected: None,
            user: "Muelle".into(),
            show_hidden: false,
            show_pinned,
            show_recommended,
            hold: None,
        }
    }

    fn has_heading(screen: &Screen, wanted: Heading) -> bool {
        screen
            .headings
            .iter()
            .any(|(heading, _)| *heading == wanted)
    }

    #[test]
    fn hidden_sections_leave_the_layout_and_keep_their_items() {
        let all = launch(true, true);
        let shown = all.screen();
        assert!(has_heading(&shown, Heading::Pinned));
        assert!(has_heading(&shown, Heading::Recommended));
        let first_app = shown.area(Slot::App(0)).expect("first app shown").top;

        // Only Recommended: Pinned takes no room, and its items are still there
        // for when the switch is turned back on.
        let no_pins = launch(false, true);
        let screen = no_pins.screen();
        assert!(!has_heading(&screen, Heading::Pinned));
        assert!(screen.area(Slot::Pinned(0)).is_none());
        assert_eq!(no_pins.pinned.len(), 4);
        assert!(has_heading(&screen, Heading::Recommended));
        assert!(screen.area(Slot::Recommended(0)).is_some());
        let pinned_heading = shown
            .headings
            .iter()
            .find(|(heading, _)| *heading == Heading::Pinned)
            .unwrap()
            .1
            .top;
        let recommended_heading = screen
            .headings
            .iter()
            .find(|(heading, _)| *heading == Heading::Recommended)
            .unwrap()
            .1
            .top;
        assert_eq!(
            recommended_heading, pinned_heading,
            "Recommended takes Pinned's place at the top"
        );
        assert!(screen.area(Slot::App(0)).unwrap().top < first_app);

        // Only Pinned: Recommended goes away and All apps moves up too.
        let no_recommended = launch(true, false);
        let screen = no_recommended.screen();
        assert!(has_heading(&screen, Heading::Pinned));
        assert!(!has_heading(&screen, Heading::Recommended));
        assert!(screen.area(Slot::Recommended(0)).is_none());
        assert_eq!(no_recommended.recommended.len(), 2);
        assert!(screen.area(Slot::App(0)).unwrap().top < first_app);

        // Neither: All apps starts right under the search field, with no gap.
        let bare = launch(false, false).screen();
        assert!(!has_heading(&bare, Heading::Pinned));
        assert!(!has_heading(&bare, Heading::Recommended));
        assert!(has_heading(&bare, Heading::AllApps));
        let all_apps = bare
            .headings
            .iter()
            .find(|(heading, _)| *heading == Heading::AllApps)
            .expect("All apps heading")
            .1
            .top;
        assert!(all_apps < screen.area(Slot::App(0)).unwrap().top);
        assert!(
            all_apps < shown.area(Slot::Recommended(0)).unwrap().top,
            "without sections All apps takes the top"
        );
    }
}

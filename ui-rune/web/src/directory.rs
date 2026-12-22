//! One directory for mentions, group membership, profiles and the org chart.
use crate::Teams;
use teams_core::api::{OrgChart, OrgPerson, PeopleCard};

use super::workspace::email;

// Object id, role, team, reports to, presence.
const STAFF: &[(&str, &str, &str, &str, &str)] = &[
    ("fx-theo", "Managing Director", "Larkspur", "", "Busy"),
    ("fx-lena", "Lead Designer", "Design", "fx-theo", "Available"),
    ("fx-jonah", "Engineering Director", "Engineering", "fx-theo", "Busy"),
    ("fx-priya", "Product Lead", "Product", "fx-theo", "Available"),
    ("fx-me", "Product Engineer", "Engineering", "fx-jonah", "Available"),
    ("fx-sam", "Reliability Engineer", "Engineering", "fx-jonah", "Away"),
    ("fx-tomas", "Build Engineer", "Engineering", "fx-jonah", "Available"),
    ("fx-ada", "Platform Engineer", "Engineering", "fx-jonah", "Busy"),
    ("fx-oskar", "Security Engineer", "Engineering", "fx-jonah", "Away"),
    ("fx-mira", "Product Designer", "Design", "fx-lena", "Busy"),
    ("fx-yara", "Accessibility Specialist", "Design", "fx-lena", "Available"),
    ("fx-felix", "Interaction Designer", "Design", "fx-lena", "Away"),
    ("fx-kenji", "Program Manager", "Product", "fx-priya", "Available"),
    ("fx-ruth", "Data Analyst", "Product", "fx-priya", "Busy"),
    ("fx-nina", "Technical Writer", "Product", "fx-priya", "Available"),
];

pub(super) fn seed(s: &mut Teams) {
    let mut model = s.m.write();
    let m = &mut *model;
    let names = &mut m.sidebar.names;
    for c in &m.sidebar.recent {
        if let Some(id) = &c.user_id {
            names.insert(id.clone(), c.title.clone());
        }
    }
    names.insert("fx-lena".into(), "Clara Whitmore".into());
    names.insert(m.me.id.clone(), m.me.name.clone());
    m.people.mine = Some("Available".into());
    let staff: Vec<_> = STAFF.iter().filter_map(|&(id, title, team, manager, status)| {
        let name = names.get(id)?;
        let person = OrgPerson {
            id: id.into(), name: name.clone(), title: title.into(), department: team.into(),
            email: email(name), location: "London".into(),
            reports: STAFF.iter().filter(|row| row.3 == id).count(),
        };
        m.people.presence.insert(id.into(), status.into());
        Some((person, manager))
    }).collect();
    for (person, manager) in &staff {
        let mut card = PeopleCard {
            name: person.name.clone(), title: person.title.clone(), department: person.department.clone(),
            office: person.location.clone(), email: person.email.clone(),
            work_start: "09:00:00".into(), work_end: "17:30:00".into(),
            work_days: ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday"].map(String::from).to_vec(),
            ..Default::default()
        };
        let mut chart = OrgChart { person: person.clone(), ..Default::default() };
        let mut next = *manager;
        while let Some((boss, above)) = staff.iter().find(|(p, _)| p.id == next) {
            chart.chain.push(boss.clone());
            next = above;
        }
        if let Some(boss) = chart.chain.first() {
            card.manager_id.clone_from(&boss.id);
            card.manager_name.clone_from(&boss.name);
            card.manager_title.clone_from(&boss.title);
        }
        chart.chain.reverse();
        for (peer, reports_to) in &staff {
            if *reports_to == person.id {
                chart.directs.push(peer.clone());
            } else if peer.id != person.id && (reports_to == manager || peer.department == person.department && peer.id != *manager) {
                chart.works_with.push(peer.clone());
            }
        }
        m.cards.cards.insert(person.id.clone(), card);
        m.cards.orgs.insert(person.id.clone(), chart);
    }
}

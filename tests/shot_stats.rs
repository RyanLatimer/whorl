//! The statistics panel, over a year of writing that's been kept up unevenly.
//! Run with `cargo test --features shots --test shot_stats -- --ignored`.
mod shot;

use jiff::ToSpan;
use jiff::civil::Date;
use whorl::journal::today;

/// A little generator, so the same vault comes out every time.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }

    fn pick<'a>(&mut self, of: &[&'a str]) -> &'a str {
        of[self.below(of.len())]
    }
}

const SENTENCES: &[&str] = &[
    "Walked to work the long way today.",
    "The rain held off until lunch, which felt like a small win.",
    "Couldn't sleep, so I read in the kitchen until the radiator clicked off.",
    "Mum rang about the garden and we talked for an hour about nothing much.",
    "The bakery on the corner has finally closed, and there's a sign about a new place.",
    "I keep meaning to write properly about the summer, but every time I start it comes out as a list.",
    "Cooked the lentils again. They were better the second night, as they always are.",
    "Work was a grind of small things, and I was glad when it was time to go.",
    "There was a heron on the canal, standing very still as if it had been told to wait.",
    "Finished the book on the train. The ending was a bit tidy, but I didn't mind.",
    "Tried the new route home and it turned out to be ten minutes longer and much nicer.",
    "I'm not sure what I expected from the meeting, but it wasn't a biscuit tin and a long silence.",
    "Bought too many tomatoes at the market, which seems to be a yearly mistake.",
    "Rain on the skylight all afternoon, and the cat asleep on the notes I was meant to be reading.",
    "Realised I've been saying yes to things I don't want to do, mostly to avoid a short awkward moment.",
    "The light at six was extraordinary, low and orange across the flats opposite.",
    "Fixed the bike chain at last. It took an hour and a bit of swearing, and then it was fine.",
    "Long call with an old friend, the kind where you both talk over each other and it doesn't matter.",
    "Went for a swim before work. The water was colder than I'd admitted to anyone.",
    "Made a list of the things I want to finish before the end of the year, and then made a shorter one.",
    "Sat in the park for a while with nothing to do, which I'm trying to get better at.",
    "The train was delayed twenty minutes, so I wrote most of a letter on the back of an envelope.",
    "Dinner with the whole family, the table too small and everyone talking at once.",
    "It's odd how a single good conversation can make a whole day feel like it had a shape.",
    "Found a box of photographs under the stairs. Half of them are of people I can't name now.",
    "Spent the morning on the spreadsheet, which is never as bad as I'm expecting when I start.",
    "A walk without the phone. I counted eleven different kinds of bird and then lost count.",
    "Read the first chapter aloud to myself to see whether it works, and mostly it does.",
    "Shopping list: oats, lemons, the good coffee, and something for Sunday that isn't pasta.",
    "The kettle has a new noise, a sort of sigh before it boils, and I'm oddly fond of it.",
    "I was short with someone at the shop and I've thought about it all evening. I'll apologise tomorrow.",
    "Quiet day. Did the laundry, answered two emails, and sat with the window open for ages.",
    "Stayed up too late reading about lighthouses, which was not on the plan but was lovely.",
    "The garden is a mess but the beans have come up, and that counts for something.",
    "A long queue at the post office, and an argument between two people about a parcel.",
    "Started the morning badly and then, for no clear reason, it turned round.",
    "Thought about moving somewhere quieter, then remembered I like the noise of the street.",
    "Cold enough for gloves. Dug them out of the coat pocket and found a bus ticket from March.",
    "Took the long way home past the old school, which has been painted a strange shade of green.",
    "I want to be the kind of person who writes a little every day, even when it's only the weather.",
    "Had the best soup I've had in ages at the place by the station, with bread that was still warm.",
    "Everything took longer than it should, and by the evening I just wanted to sit down with a cup of tea.",
    "A small good thing: the post came, and it was a card from somebody I didn't expect.",
    "Tried to plan the trip and got lost in maps for an hour. Still no decision about the train or the coach.",
    "The meeting ran over, but the last ten minutes were the useful ones, which is how it always goes.",
    "Watched the sun come up from the balcony with a blanket round my shoulders and no plan at all.",
    "Made pancakes for no reason. Everyone ate them, which is the best kind of reason.",
    "Rearranged the shelves and found three half-finished notebooks, each of them a bit embarrassing.",
    "Looked at the same painting for a long time and felt, for once, that I was seeing it properly.",
    "Lost my keys twice, found them both times in places that make no sense.",
    "The dog next door has started barking at the postman, who seems to have accepted it as part of the job.",
];

/// Thoughts that a paragraph might set off, as a list.
const THOUGHTS: &[&str] = &[
    "Maybe the slow way is the point.",
    "What would it look like to finish one thing before starting the next?",
    "Ask about the garden next time.",
    "Sundays are for nothing, and I should defend that.",
    "The lentils again. Fine.",
    "Could I write this down more kindly?",
    "Get the bike looked at before winter.",
    "Remember how good the bread was.",
    "Less screen after ten.",
    "Stop checking the weather every hour.",
];

/// Paragraphs of the sentences, with the odd list of thoughts under one, until `target` words.
fn entry(rng: &mut Rng, target: usize) -> String {
    let mut out = String::new();
    let mut count = 0;
    while count < target {
        let mut para = String::new();
        for _ in 0..2 + rng.below(4) {
            if !para.is_empty() {
                para.push(' ');
            }
            para.push_str(rng.pick(SENTENCES));
        }
        count += para.split_whitespace().count();
        if !out.is_empty() {
            out.push_str("\n\n");
        }
        out.push_str(&para);
        if rng.below(4) == 0 && count < target {
            out.push_str("\n\n");
            let n = 1 + rng.below(3);
            for i in 0..n {
                let thought = rng.pick(THOUGHTS);
                count += thought.split_whitespace().count();
                out.push_str(&format!("- {thought}\n"));
                if i == 0 && rng.below(2) == 0 {
                    let sub = rng.pick(THOUGHTS);
                    count += sub.split_whitespace().count();
                    out.push_str(&format!("  - {sub}\n"));
                }
            }
        }
    }
    out
}

/// The length of a day: most are a paragraph or two, some are long, and a few hardly anything.
fn length(rng: &mut Rng) -> usize {
    match rng.below(100) {
        0..=11 => 12 + rng.below(60),
        12..=69 => 150 + rng.below(280),
        _ => 480 + rng.below(620),
    }
}

/// The year before today, written in runs with gaps between, the way a habit comes and goes.
fn vault() -> Vec<(String, String)> {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let now = today();
    let mut files = vec![];
    let (mut run, mut gap) = (0usize, 0usize);
    for back in (1..=364).rev() {
        let d: Date = now.checked_sub(back.days()).unwrap();
        // One long stretch in the summer, so the longest streak isn't the one that's still going.
        if back == 150 {
            (run, gap) = (21, 0);
        }
        if run == 0 && gap == 0 {
            run = 2 + rng.below(11);
        }
        if gap > 0 {
            gap -= 1;
            continue;
        }
        // Each run of days is set off by a gap.
        if run == 0 {
            gap = 1 + rng.below(8);
            continue;
        }
        run -= 1;
        let target = length(&mut rng);
        let text = entry(&mut rng, target);
        files.push((format!("{d}.whorl"), text));
        if run == 0 {
            gap = 1 + rng.below(8);
        }
    }
    files.push(("TODAY.whorl".into(), today_entry()));
    files.push(("Notes/Bread.whorl".into(), "# Bread\n\n- Wholemeal with the rye starter.\n- Bake at 230 for the first ten minutes, then drop it.\n\nThe loaf from Sunday was the best so far.\n".into()));
    files.push(("Notes/Reading.whorl".into(), "# Reading\n\nThe lighthouse book, and the one about bees.\n\n- Ask Mum for the hand-written recipes.\n".into()));
    files
}

/// Today, written as the page is open: a few paragraphs and some thoughts that came from them.
fn today_entry() -> String {
    "Up early and out before the rain. The bakery on the corner has a queue again, which is a good sign.\n\n\
     - I should write more in the mornings, before the day gets its hands on me.\n  - The quiet is the best part.\n\n\
     Long call with Sam about the cottage. They're thinking about the coast in May and I'm not sure I can get the time off.\n\n\
     - Check the train times before deciding anything.\n\n\
     Cooked a proper dinner for once, with the lentils and the last of the lemons. It came out better than it had any right to.\n\n\
     - Keep a small list of things that went well, so the bad days have something to lean against.\n"
        .into()
}

#[test]
#[ignore]
fn stats() {
    let files = vault();
    let refs: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), t.as_str())).collect();
    let mut s = shot::Shot::new("stats", &refs, false);
    s.click("stats-open");
    s.save("stats");
}

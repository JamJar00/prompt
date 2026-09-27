use std::env;
use std::path::{Path, PathBuf};

use async_process::Command;
use clap::Parser;
use colored::Colorize;
use futures::TryFutureExt;
use homedir::get_my_home;

#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
struct Args {
    #[arg(short, long, default_value_t = 0)]
    exit_code: u8,

    #[arg(short, long)]
    message: Option<String>,

    #[arg(long)]
    explain: bool,

    #[arg(long)]
    iterm2: bool,
}

fn parse_output(output_res: Result<async_process::Output, std::io::Error>) -> Option<String> {
    if let Ok(output) = output_res {
        if output.status.success() {
            String::from_utf8(output.stdout).map_or(None, |mut x| {
                x.retain(|c| !c.is_whitespace());
                if x.len() == 0 {
                    None
                } else {
                    Some(x)
                }
            })
        } else {
            None
        }
    } else {
        None
    }
}

fn get_codespace_name() -> Option<String> {
    let codespace_name = env::var("CODESPACE_NAME").ok();
    codespace_name.map(|x| {
        match x.rfind('-') {
            Some(pos) => x[..pos].to_owned(),
            None => x
        }
    })
}

fn get_current_working_directory() -> PathBuf {
    let current_dir = env::current_dir().expect("No current working directory?");

    if let Ok(Some(home_dir)) = get_my_home() {
        if current_dir.starts_with(&home_dir) {
            return Path::new("~").join(current_dir.strip_prefix(&home_dir).unwrap());
        }

        return current_dir;
    }

    current_dir
}

async fn is_in_git_repository() -> bool {
    let output_res = Command::new("git")
        .arg("rev-parse")
        .arg("--is-inside-work-tree")
        .output()
        .await;

    parse_output(output_res).map(|x| x == "true").unwrap_or(false)
}

enum GitState {
    RebaseInteractive,
    RebaseMerge,
    Rebase,
    ApplyMailbox,
    ApplyMailboxOrRebase,
    Merge,
    Revert,
    CherryPick,
    Bisect
}

fn get_git_state() -> Option<GitState> {
    let git_dir = Path::new("./.git");

    // Taken from libgit https://github.com/libgit2/libgit2/blob/main/src/libgit2/repository.c#L3697 - git_repository_state function
    if git_dir.join("rebase-merge").join("interactive").is_file() {
		Some(GitState::RebaseInteractive)
    } else if git_dir.join("rebase-merge").is_dir() {
		Some(GitState::RebaseMerge)
    } else if git_dir.join("rebase-apply").join("rebasing").is_file() {
		Some(GitState::Rebase)
    } else if git_dir.join("rebase-apply").join("applying").is_file() {
		Some(GitState::ApplyMailbox)
    } else if git_dir.join("rebase-apply").is_dir() {
		Some(GitState::ApplyMailboxOrRebase)
    } else if git_dir.join("MERGE_HEAD").is_file() {
		Some(GitState::Merge)
    } else if git_dir.join("REVERT_HEAD").is_file() {
        Some(GitState::Revert)
	} else if git_dir.join("CHERRY_PICK_HEAD").is_file() {
        Some(GitState::CherryPick)
	} else if git_dir.join("BISECT_LOG").is_file() {
        Some(GitState::Bisect)
    } else {
        None
    }
}

async fn get_best_git_name() -> Option<String> {
    let branch_future = get_git_branch();
    let commit_future = get_git_commit();
    let tag_future = get_git_tag();

    let (branch, commit, tag) = futures::join!(branch_future, commit_future, tag_future);

    if branch.is_some() || commit.is_some() || tag.is_some() {
        Some(branch.unwrap_or(commit.unwrap_or("".to_owned())) + &tag.as_ref().map(|t| " [".to_string() + t + "]").unwrap_or("".to_string()))
    } else {
        None
    }
}

async fn get_git_tag() -> Option<String> {
    let output_res = Command::new("git")
        .arg("tag")
        .arg("--points-at")
        .arg("HEAD")
        .output()
        .await;

    parse_output(output_res)
}

async fn get_git_branch() -> Option<String> {
    let output_res = Command::new("git")
        .arg("branch")
        .arg("--show-current")
        .output()
        .await;

    parse_output(output_res)
}

async fn get_git_commit() -> Option<String> {
    let output_res = Command::new("git")
        .arg("rev-parse")
        .arg("--short")
        .arg("HEAD")
        .output()
        .await;

    parse_output(output_res)
}

enum UncommittedChanges {
    None,
    FilesChanged,
    FilesNotAdded
}

async fn get_uncommitted_changes() -> UncommittedChanges {
    let output1_future = Command::new("git")
        .arg("diff")
        .arg("--quiet")
        .output();

    let output1_timed_future = tokio::time::timeout(std::time::Duration::from_millis(500), output1_future).unwrap_or_else(|e| Result::Err(e.into()));

    let output2_future = Command::new("git")
        .arg("diff")
        .arg("--cached")
        .arg("--quiet")
        .output();

    if let Ok((output1, output2)) = futures::try_join!(output1_timed_future, output2_future) {
        if output1.status.success() && output2.status.success() {
            let output3 = Command::new("git")
                .arg("ls-files")
                .arg("--other")
                .arg("--exclude-standard")
                .arg("--deleted")
                .output()
                .await;

            if output3.map(|x| x.stdout.len() == 0).unwrap_or(false) {
                return UncommittedChanges::None;
            } else {
                return UncommittedChanges::FilesNotAdded;
            }
        } else {
            return UncommittedChanges::FilesChanged;
        }
    } else {
        return UncommittedChanges::FilesChanged;
    }
}

enum UnpushedChanges {
    None,
    UnpushedChanges,
    UnpulledChanges,
    NoUpstreamBranch
}

async fn get_unpushed_changes() -> UnpushedChanges {
    let output1 = Command::new("git")
        .arg("log")
        .arg("@{u}..")
        .output()
        .await;

    if output1.map(|x| x.stdout.len() == 0).unwrap_or(false) {
        let output2_future = Command::new("git")
            .arg("rev-parse")
            .arg("HEAD")
            .output();

        let output3_future = Command::new("git")
            .arg("rev-parse")
            .arg("@{u}")
            .output();

        let (output2, output3) = futures::join!(output2_future, output3_future);

        let head = parse_output(output2);

        let u = parse_output(output3);

        if u.is_none() {
            return UnpushedChanges::NoUpstreamBranch;
        } else if head == u {
            return UnpushedChanges::None;
        } else {
            return UnpushedChanges::UnpulledChanges;
        }
    } else {
        return UnpushedChanges::UnpushedChanges;
    }
}

async fn get_git_errors() -> bool {
    let output_res = Command::new("git")
        .arg("diff")
        .arg("--check")
        .output()
        .await;

    return output_res.map_or(true, |x| !x.status.success())
}

async fn get_git_unmerged() -> usize {
    let output_res = Command::new("git")
        .arg("status")
        .arg("--porcelain")
        .output()
        .await;

    return parse_output(output_res).map_or(0, |x| x.split("\n").filter(|y| y.starts_with("UU")).count());
}

async fn get_k8s_context() -> Option<String> {
    let output_res = Command::new("kubectl")
        .arg("config")
        .arg("current-context")
        .output()
        .await;

    parse_output(output_res)
}

async fn get_k8s_namespace() -> Option<String> {
    let output_res = Command::new("kubectl")
        .arg("config")
        .arg("view")
        .arg("--minify")
        .arg("--output")
        .arg("jsonpath={..namespace}")
        .output()
        .await;

    parse_output(output_res)
}

fn get_aws_profile() -> Option<String> {
    env::var("AWS_PROFILE").ok()
}

fn get_aws_region() -> Option<String> {
    env::var("AWS_REGION").ok().or(env::var("AWS_DEFAULT_REGION").ok()).or(env::var("AWS_PROFILE_REGION").ok())
}

#[tokio::main]
async fn main() {
    let args = Args::parse();

    // Colored likes to follow the environment, however prompts appear like pipes and it disables
    // colour!
    colored::control::set_override(true);

    let codespace_name = get_codespace_name();

    let current_dir = get_current_working_directory();

    let is_in_git_repostory = is_in_git_repository().await;

    let current_context_future = get_k8s_context();
    let current_namespace_future = get_k8s_namespace();

    let aws_profile = get_aws_profile();
    let aws_region = get_aws_region();

    let chevron_a = match args.exit_code {
        0 => "❯".green().bold(),
        _ => "❯".red().bold()
    };

    let current_context;
    let current_namespace;
    let current_branch;
    let git_state;
    let git_errors;
    let git_unmerged;
    let chevron_b;
    let chevron_c;
    if is_in_git_repostory {
        git_state = get_git_state();

        let current_branch_future = get_best_git_name();

        let uncommitted_changes_future = get_uncommitted_changes();

        let unpushed_changes_future = get_unpushed_changes();

        let git_errors_future = get_git_errors();

        let git_unmerged_future = get_git_unmerged();

        let uncommitted_changes;
        let unpushed_changes;
        (current_context, current_namespace, current_branch, uncommitted_changes, unpushed_changes, git_errors, git_unmerged) = futures::join!(
            current_context_future,
            current_namespace_future,
            current_branch_future,
            uncommitted_changes_future,
            unpushed_changes_future,
            git_errors_future,
            git_unmerged_future
        );

        chevron_b = match uncommitted_changes {
            UncommittedChanges::None => "❯".green().bold(),
            UncommittedChanges::FilesChanged => "❯".yellow().bold(),
            UncommittedChanges::FilesNotAdded => "❯".blue().bold()
        };

        chevron_c = match unpushed_changes {
            UnpushedChanges::None => "❯".green().bold(),
            UnpushedChanges::UnpushedChanges => "❯".yellow().bold(),
            UnpushedChanges::UnpulledChanges => "❯".blue().bold(),
            UnpushedChanges::NoUpstreamBranch => "❯".white().bold()
        };
    } else {
        git_state = None;
        current_branch = None;
        git_errors = false;
        git_unmerged = 0;

        chevron_b = "❯".bold();
        chevron_c = "❯".bold();

        (current_context, current_namespace) = futures::join!(current_context_future, current_namespace_future);
    }

    // Not really sure what some of these git states are but they seem important
    let git_state = git_state.map(|s| match s {
        GitState::RebaseInteractive => "(interactive rebase)",
        GitState::RebaseMerge => "(rebase merge)",
        GitState::Rebase => "(rebase)",
        GitState::ApplyMailbox => "(AM)",
        GitState::ApplyMailboxOrRebase => "(AM/rebase)",
        GitState::Merge => "(merge)",
        GitState::Revert => "(revert)",
        GitState::CherryPick => "(cherry-pick)",
        GitState::Bisect => "(bisect)"
    });

    if args.explain {
        println!(
            "\n    {}{}{}\n    ││└ Unpushed changes (yellow)/Unpulled changes (blue)/No upstream (white)\n    │└─ Uncommitted changes (yellow)/Untracked files (blue)\n    └── Exit code",
            chevron_a,
            chevron_b,
            chevron_c
        );
    } else {
        let top_line = vec![
            codespace_name.map(|x| x.blue().bold()),
            Some(format!("{}", current_dir.display()).cyan().bold()),
            args.message.map(|x| x.green().bold()),
            current_branch.map(|x| x.purple().bold()),
            git_state.map(|x| x.purple().bold()),
            if git_errors { Some("\u{26A0}\u{FE0F}".bold()) } else { None },
            if git_unmerged > 0 { Some(format!("({})", git_unmerged).purple().bold()) } else { None },
            current_context.map(|x| x.bright_blue().bold()),
            current_namespace.map(|x| x.bright_blue().bold()),
            aws_profile.map(|x| x.red().bold()),
            aws_region.map(|x| x.red().bold()),
        ];

        println!(
            "\n{}{}\n{}{}{} ",
            if args.iterm2 { "\x1b]1337;SetMark\x07 " } else { "" },
            top_line.iter().filter(|x| x.is_some()).map(|x| x.as_ref().unwrap().to_string()).collect::<Vec<_>>().join(" "),
            chevron_a,
            chevron_b,
            chevron_c
        );
    }
}

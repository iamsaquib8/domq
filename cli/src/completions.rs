//! `domq completions SHELL`: completion scripts for bash, zsh, fish and
//! PowerShell, written from the option tables that parsing uses
//! ([`args::main_options`], [`args::FILE_SUBCOMMANDS`],
//! [`args::SUBCOMMANDS`]), with the descriptions from `--help`, so they
//! cannot drift.

use crate::args::{self, Opt, Shell};
use crate::manpage;

/// An option with its one-line description.
struct Described<'o> {
    opt: &'o Opt,
    about: String,
}

/// The options of a command, described from its help text (or the main
/// one's, for `domq mcp --help`).
fn described<'o>(help: &str, options: impl IntoIterator<Item = &'o Opt>) -> Vec<Described<'o>> {
    options
        .into_iter()
        .map(|opt| Described {
            opt,
            about: manpage::summary(help, opt)
                .or_else(|| manpage::summary(args::HELP, opt))
                .unwrap_or_else(|| opt.long.to_string()),
        })
        .collect()
}

/// A subcommand that takes options and files, described.
struct Subcommand<'o> {
    name: &'static str,
    options: Vec<Described<'o>>,
}

/// The completion script for `shell`.
pub fn script(shell: Shell) -> String {
    let main = described(args::HELP, args::main_options());
    let subs: Vec<Subcommand<'_>> = args::FILE_SUBCOMMANDS
        .iter()
        .map(|&(name, help, options)| Subcommand {
            name,
            options: described(help, options),
        })
        .collect();
    let mcp = described(args::MCP_HELP, args::MCP_OPTIONS);
    let serve = described(args::SERVE_HELP, args::SERVE_OPTIONS);
    match shell {
        Shell::Bash => bash(&main, &subs, &mcp, &serve),
        Shell::Zsh => zsh(&main, &subs, &mcp, &serve),
        Shell::Fish => fish(&main, &subs, &mcp, &serve),
        Shell::Powershell => powershell(&main, &subs, &mcp, &serve),
    }
}

/// `--long` and `-s` for every option.
fn spellings(options: &[Described<'_>]) -> Vec<String> {
    let mut words: Vec<String> = options
        .iter()
        .map(|d| format!("--{}", d.opt.long))
        .collect();
    words.extend(
        options
            .iter()
            .filter_map(|d| d.opt.short.map(|c| format!("-{c}"))),
    );
    words
}

/// `-a|--attribute` for a `case` pattern.
fn pattern(opt: &Opt) -> String {
    match opt.short {
        Some(c) => format!("-{c}|--{}", opt.long),
        None => format!("--{}", opt.long),
    }
}

/// The bash `case "$prev"` arms completing the values of `options`.
fn bash_values(options: &[Described<'_>], indent: &str) -> String {
    let mut arms = String::new();
    for d in options.iter().filter(|d| d.opt.value.is_some()) {
        let action = if !d.opt.choices.is_empty() {
            format!(
                "COMPREPLY=($(compgen -W \"{}\" -- \"$cur\"))",
                d.opt.choices.join(" ")
            )
        } else if d.opt.takes_file() {
            "while IFS= read -r f; do COMPREPLY+=(\"$f\"); done < <(compgen -f -- \"$cur\")"
                .to_string()
        } else {
            ":".to_string()
        };
        arms.push_str(&format!(
            "{indent}{}) {action}; return ;;\n",
            pattern(d.opt)
        ));
    }
    arms
}

/// The bash `case` arms for the subcommands that take options and files.
fn bash_subcommands(subs: &[Subcommand<'_>]) -> String {
    let mut arms = String::new();
    for sub in subs {
        arms.push_str(&format!(
            r#"            {name})
                case "$prev" in
{values}                esac
                if [[ "$cur" == -* ]]; then
                    COMPREPLY=($(compgen -W "{words}" -- "$cur"))
                else
                    while IFS= read -r f; do COMPREPLY+=("$f"); done < <(compgen -f -- "$cur")
                fi
                return ;;
"#,
            name = sub.name,
            values = bash_values(&sub.options, "                    "),
            words = spellings(&sub.options).join(" "),
        ));
    }
    arms
}

fn bash(
    main: &[Described<'_>],
    subs: &[Subcommand<'_>],
    mcp: &[Described<'_>],
    serve: &[Described<'_>],
) -> String {
    let subcommands: Vec<&str> = args::SUBCOMMANDS.iter().map(|&(name, _)| name).collect();
    format!(
        r#"# bash completion for domq, printed by `domq completions bash`.
# Load it with: source <(domq completions bash)

_domq() {{
    local cur prev
    cur="${{COMP_WORDS[COMP_CWORD]}}"
    prev="${{COMP_WORDS[COMP_CWORD-1]}}"
    COMPREPLY=()
    # --option=value: bash splits at the '='.
    if [[ "$cur" == "=" ]]; then
        cur=""
    elif [[ "$prev" == "=" && $COMP_CWORD -gt 1 ]]; then
        prev="${{COMP_WORDS[COMP_CWORD-2]}}"
    fi
    if [[ $COMP_CWORD -gt 1 ]]; then
        case "${{COMP_WORDS[1]}}" in
{file_subcommands}            mcp)
                case "$prev" in
{mcp_values}                esac
                if [[ "$cur" == -* ]]; then
                    COMPREPLY=($(compgen -W "{mcp_words}" -- "$cur"))
                fi
                return ;;
            serve)
                case "$prev" in
{serve_values}                esac
                if [[ "$cur" == -* ]]; then
                    COMPREPLY=($(compgen -W "{serve_words}" -- "$cur"))
                fi
                return ;;
            completions)
                if [[ $COMP_CWORD -eq 2 ]]; then
                    COMPREPLY=($(compgen -W "{shells}" -- "$cur"))
                fi
                return ;;
            man)
                return ;;
        esac
    fi
    case "$prev" in
{main_values}    esac
    if [[ "$cur" == -* ]]; then
        COMPREPLY=($(compgen -W "{main_words}" -- "$cur"))
    elif [[ $COMP_CWORD -eq 1 ]]; then
        COMPREPLY=($(compgen -W "{subcommands}" -- "$cur"))
    fi
}}

complete -o filenames -F _domq domq
"#,
        file_subcommands = bash_subcommands(subs),
        mcp_values = bash_values(mcp, "                    "),
        mcp_words = spellings(mcp).join(" "),
        serve_values = bash_values(serve, "                    "),
        serve_words = spellings(serve).join(" "),
        shells = args::SHELL_NAMES.join(" "),
        main_values = bash_values(main, "        "),
        main_words = spellings(main).join(" "),
        subcommands = subcommands.join(" "),
    )
}

/// `text` inside a single-quoted zsh word, within an `_arguments` `[…]`
/// description.
fn zsh_quote(text: &str) -> String {
    text.replace('\'', "'\\''")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

/// The `_arguments` specs for `options`, one per line.
fn zsh_specs(options: &[Described<'_>], indent: &str) -> String {
    let mut specs = String::new();
    for d in options {
        let opt = d.opt;
        let names: Vec<(String, &str)> = opt
            .short
            .map(|c| (format!("-{c}"), "+"))
            .into_iter()
            .chain([(format!("--{}", opt.long), "=")])
            .collect();
        let exclusive = if opt.repeatable {
            "*".to_string()
        } else {
            let all: Vec<&str> = names.iter().map(|(n, _)| n.as_str()).collect();
            format!("({})", all.join(" "))
        };
        let action = match opt.value {
            None => String::new(),
            Some(value) if !opt.choices.is_empty() => {
                format!(":{value}:({})", opt.choices.join(" "))
            }
            Some(value) if opt.takes_file() => format!(":{value}:_files"),
            Some(value) => format!(":{value}: "),
        };
        for (name, takes) in &names {
            let takes = if opt.value.is_some() { *takes } else { "" };
            specs.push_str(&format!(
                "{indent}'{exclusive}{name}{takes}[{}]{action}' \\\n",
                zsh_quote(&d.about)
            ));
        }
    }
    specs
}

/// The zsh `case` arms for the subcommands that take options and files.
fn zsh_subcommands(subs: &[Subcommand<'_>]) -> String {
    let mut arms = String::new();
    for sub in subs {
        arms.push_str(&format!(
            "      {name})\n        shift words; (( CURRENT-- ))\n        _arguments -s \\\n{specs}          '*:file:_files'\n        return ;;\n",
            name = sub.name,
            specs = zsh_specs(&sub.options, "          "),
        ));
    }
    arms
}

fn zsh(
    main: &[Described<'_>],
    subs: &[Subcommand<'_>],
    mcp: &[Described<'_>],
    serve: &[Described<'_>],
) -> String {
    let commands: String = args::SUBCOMMANDS
        .iter()
        .map(|(name, about)| format!("    '{name}:{}'\n", zsh_quote(about)))
        .collect();
    format!(
        r#"#compdef domq
# zsh completion for domq, printed by `domq completions zsh`.
# Save it as _domq in a directory on $fpath, or load it with:
#   source <(domq completions zsh)

_domq() {{
  local context state state_descr line
  typeset -A opt_args
  local -a commands=(
{commands}  )
  if (( CURRENT > 2 )); then
    case ${{words[2]}} in
{file_subcommands}      mcp)
        shift words; (( CURRENT-- ))
        _arguments \
{mcp_specs}          && return
        return ;;
      serve)
        shift words; (( CURRENT-- ))
        _arguments \
{serve_specs}          '1:address (a PORT, or HOST and PORT): ' && return
        return ;;
      completions)
        shift words; (( CURRENT-- ))
        _arguments '1:shell:({shells})'
        return ;;
      man)
        return ;;
    esac
  fi
  _arguments -s -S \
{main_specs}    '1: :->first' \
    '*:CSS selector: '
  if [[ $state == first ]]; then
    _describe -t commands 'domq subcommand' commands
  fi
}}

if [[ $zsh_eval_context[-1] == loadautofunc ]]; then
  _domq "$@"
else
  compdef _domq domq
fi
"#,
        file_subcommands = zsh_subcommands(subs),
        mcp_specs = zsh_specs(mcp, "          "),
        serve_specs = zsh_specs(serve, "          "),
        shells = args::SHELL_NAMES.join(" "),
        main_specs = zsh_specs(main, "    "),
    )
}

/// `text` as a single-quoted fish string.
fn fish_quote(text: &str) -> String {
    format!("'{}'", text.replace('\\', "\\\\").replace('\'', "\\'"))
}

/// `complete` lines for `options` under `condition`.
fn fish_options(options: &[Described<'_>], condition: &str) -> String {
    let mut lines = String::new();
    for d in options {
        let opt = d.opt;
        let mut line = format!("complete -c domq -n {}", fish_quote(condition));
        if let Some(c) = opt.short {
            line.push_str(&format!(" -s {c}"));
        }
        line.push_str(&format!(" -l {}", opt.long));
        if opt.value.is_some() {
            if !opt.choices.is_empty() {
                line.push_str(&format!(" -x -a {}", fish_quote(&opt.choices.join(" "))));
            } else if opt.takes_file() {
                line.push_str(" -r -F");
            } else {
                line.push_str(" -x");
            }
        }
        line.push_str(&format!(" -d {}\n", fish_quote(&d.about)));
        lines.push_str(&line);
    }
    lines
}

fn fish(
    main: &[Described<'_>],
    subs: &[Subcommand<'_>],
    mcp: &[Described<'_>],
    serve: &[Described<'_>],
) -> String {
    let names: Vec<&str> = args::SUBCOMMANDS.iter().map(|&(name, _)| name).collect();
    let mut out = String::from(
        "# fish completion for domq, printed by `domq completions fish`.\n\
         # Save it as ~/.config/fish/completions/domq.fish, or load it with:\n\
         #   domq completions fish | source\n\n\
         complete -c domq -f\n",
    );
    for (name, about) in args::SUBCOMMANDS {
        out.push_str(&format!(
            "complete -c domq -n __fish_use_subcommand -a {name} -d {}\n",
            fish_quote(about)
        ));
    }
    let main_condition = format!(
        "set -l cmd (commandline -opc); test (count $cmd) -le 1; or not contains -- $cmd[2] {}",
        names.join(" ")
    );
    let sub_is = |name: &str| {
        format!("set -l cmd (commandline -opc); test (count $cmd) -ge 2 -a \"$cmd[2]\" = {name}")
    };
    out.push_str(&fish_options(main, &main_condition));
    for sub in subs {
        let condition = sub_is(sub.name);
        out.push_str(&fish_options(&sub.options, &condition));
        out.push_str(&format!(
            "complete -c domq -n {} -F\n",
            fish_quote(&condition)
        ));
    }
    out.push_str(&fish_options(mcp, &sub_is("mcp")));
    out.push_str(&fish_options(serve, &sub_is("serve")));
    out.push_str(&format!(
        "complete -c domq -n {} -x -a {}\n",
        fish_quote(
            "set -l cmd (commandline -opc); test (count $cmd) -eq 2 -a \"$cmd[2]\" = completions"
        ),
        fish_quote(&args::SHELL_NAMES.join(" "))
    ));
    out
}

/// `text` as a single-quoted PowerShell string.
fn ps_quote(text: &str) -> String {
    format!("'{}'", text.replace('\'', "''"))
}

/// A PowerShell array of option descriptions.
fn ps_options(options: &[Described<'_>]) -> String {
    let mut items = String::new();
    for d in options {
        let opt = d.opt;
        let names: Vec<String> = opt
            .short
            .map(|c| format!("-{c}"))
            .into_iter()
            .chain([format!("--{}", opt.long)])
            .map(|n| ps_quote(&n))
            .collect();
        let choices: Vec<String> = opt.choices.iter().map(|c| ps_quote(c)).collect();
        items.push_str(&format!(
            "        [pscustomobject]@{{ Names = @({}); Value = {}; Choices = @({}); About = {} }}\n",
            names.join(", "),
            if opt.value.is_some() { "$true" } else { "$false" },
            choices.join(", "),
            ps_quote(&d.about),
        ));
    }
    items
}

fn powershell(
    main: &[Described<'_>],
    subs: &[Subcommand<'_>],
    mcp: &[Described<'_>],
    serve: &[Described<'_>],
) -> String {
    let file_subcommands: String = subs
        .iter()
        .map(|sub| {
            format!(
                "        {} = @(\n{}        )\n",
                ps_quote(sub.name),
                ps_options(&sub.options)
            )
        })
        .collect();
    let subcommands: String = args::SUBCOMMANDS
        .iter()
        .map(|(name, about)| {
            format!(
                "        [pscustomobject]@{{ Name = {}; About = {} }}\n",
                ps_quote(name),
                ps_quote(about)
            )
        })
        .collect();
    let shells: Vec<String> = args::SHELL_NAMES.iter().map(|s| ps_quote(s)).collect();
    format!(
        r#"# PowerShell completion for domq, printed by `domq completions powershell`.
# Load it with (for example in $PROFILE):
#   domq completions powershell | Out-String | Invoke-Expression

Register-ArgumentCompleter -Native -CommandName 'domq' -ScriptBlock {{
    param($wordToComplete, $commandAst, $cursorPosition)
    if ($null -eq $wordToComplete) {{ $wordToComplete = '' }}

    $main = @(
{main}    )
    # The subcommands that take options and files.
    $withFiles = @{{
{file_subcommands}    }}
    $mcp = @(
{mcp}    )
    $serve = @(
{serve}    )
    $subcommands = @(
{subcommands}    )
    $shells = @({shells})

    # The words before the one being completed.
    $words = @($commandAst.CommandElements |
        Where-Object {{ $_.Extent.EndOffset -lt $cursorPosition }} |
        ForEach-Object {{ $_.Extent.Text }})
    $command = ''
    if ($words.Count -gt 1 -and ($subcommands.Name -ccontains $words[1])) {{
        $command = $words[1]
    }}
    $prev = if ($words.Count -gt 0) {{ $words[-1] }} else {{ '' }}

    $result = {{
        param($text, $type, $about)
        [System.Management.Automation.CompletionResult]::new($text, $text, $type, $about)
    }}
    switch ($command) {{
        'man' {{ return }}
        'completions' {{
            if ($words.Count -eq 2) {{
                $shells | Where-Object {{ $_.StartsWith($wordToComplete) }} |
                    ForEach-Object {{ & $result $_ 'ParameterValue' $_ }}
            }}
            return
        }}
        'mcp' {{ $options = $mcp }}
        'serve' {{ $options = $serve }}
        default {{
            $options = if ($withFiles.ContainsKey($command)) {{ $withFiles[$command] }} else {{ $main }}
        }}
    }}

    $option = $options | Where-Object {{ $_.Names -ccontains $prev }} | Select-Object -First 1
    if ($option -and $option.Value) {{
        # A value: one of its choices, or else PowerShell's own (paths).
        $option.Choices | Where-Object {{ $_.StartsWith($wordToComplete) }} |
            ForEach-Object {{ & $result $_ 'ParameterValue' $_ }}
        return
    }}
    if ($wordToComplete.StartsWith('-')) {{
        foreach ($option in $options) {{
            foreach ($name in $option.Names) {{
                if ($name.StartsWith($wordToComplete)) {{
                    & $result $name 'ParameterName' $option.About
                }}
            }}
        }}
    }} elseif ($command -eq '' -and $words.Count -eq 1) {{
        $subcommands | Where-Object {{ $_.Name.StartsWith($wordToComplete) }} |
            ForEach-Object {{ & $result $_.Name 'Command' $_.About }}
    }}
}}
"#,
        main = ps_options(main),
        file_subcommands = file_subcommands,
        mcp = ps_options(mcp),
        serve = ps_options(serve),
        subcommands = subcommands,
        shells = shells.join(", "),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_option_and_subcommand_is_completed() {
        for shell in [Shell::Bash, Shell::Zsh, Shell::Fish, Shell::Powershell] {
            let script = script(shell);
            let subcommand_options = args::FILE_SUBCOMMANDS
                .iter()
                .flat_map(|(_, _, options)| options.iter());
            for opt in args::main_options()
                .chain(subcommand_options)
                .chain(args::MCP_OPTIONS)
                .chain(args::SERVE_OPTIONS)
            {
                let long = match shell {
                    Shell::Fish => format!("-l {}", opt.long),
                    _ => format!("--{}", opt.long),
                };
                assert!(script.contains(&long), "{shell:?}: {long}");
                for choice in opt.choices {
                    assert!(script.contains(choice), "{shell:?}: {choice}");
                }
            }
            for (name, _) in args::SUBCOMMANDS {
                assert!(script.contains(name), "{shell:?}: {name}");
            }
            for name in args::SHELL_NAMES {
                assert!(script.contains(name), "{shell:?}: {name}");
            }
        }
    }

    #[test]
    fn zsh_specs_quote_descriptions() {
        let opt = Opt {
            long: "detect-base",
            short: Some('B'),
            value: None,
            choices: &[],
            repeatable: false,
        };
        let d = [Described {
            opt: &opt,
            about: "Use the document's <base href> [x]".into(),
        }];
        assert_eq!(
            zsh_specs(&d, ""),
            "'(-B --detect-base)-B[Use the document'\\''s <base href> \\[x\\]]' \\\n\
             '(-B --detect-base)--detect-base[Use the document'\\''s <base href> \\[x\\]]' \\\n"
        );
    }
}

use std::process::Command;

#[test]
fn completions_work_for_both_binary_names() {
    for (binary, name) in [
        (env!("CARGO_BIN_EXE_fcp"), "fcp"),
        (env!("CARGO_BIN_EXE_ferricp"), "ferricp"),
    ] {
        for shell in ["bash", "zsh", "powershell"] {
            let output = Command::new(binary)
                .args(["completions", shell])
                .output()
                .unwrap();
            assert!(output.status.success());
            let script = String::from_utf8(output.stdout).unwrap();
            let registration = match shell {
                "bash" => format!("complete -F _{name} "),
                "zsh" => format!("#compdef {name}"),
                "powershell" => format!("-CommandName '{name}'"),
                _ => unreachable!(),
            };
            assert!(script.contains(&registration), "{name} {shell}");
            assert!(output.stderr.is_empty());
        }
    }
}

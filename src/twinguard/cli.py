from rich.console import Console

from twinguard.wizard import run_wizard

console = Console()


def main() -> int:
    try:
        run_wizard(console)
        return 0
    except KeyboardInterrupt:
        console.print("\n[yellow]Cancelled by user. No changes were finalised.[/yellow]")
        return 130
    except Exception as exc:
        message = str(exc)
        if "Windows console" in message or "winpty" in message:
            console.print(
                "\n[red bold]TwinGuard can't run interactive prompts in this terminal.[/red bold]\n"
                "On Windows, run TwinGuard from [bold]cmd.exe[/bold], [bold]PowerShell[/bold], "
                "or [bold]Windows Terminal[/bold] — not from Git Bash / MinTTY / Cygwin."
            )
            return 2
        console.print(f"\n[red bold]Unexpected error:[/red bold] {exc}")
        console.print_exception()
        return 1

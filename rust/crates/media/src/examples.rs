//! Starter programs, the same three ideas in every language: output, reading input, function and loop.
pub const EXAMPLES: [(&str, [&str; 3]); 10] = [
    ("javascript", [
        r##"// Mostra um texto na saída
console.log('Olá, mundo!');
"##,
        r##"// Lê um nome do campo "Entrada" e cumprimenta
const nome = require('fs').readFileSync(0, 'utf8').trim() || 'visitante';
console.log(`Olá, ${nome}!`);
"##,
        r##"// Função + laço: tabuada do 7
function tabuada(n) {
  for (let i = 1; i <= 10; i++) console.log(`${n} x ${i} = ${n * i}`);
}
tabuada(7);
"##,
    ]),
    ("python", [
        r##"# Mostra um texto na saída
print("Olá, mundo!")
"##,
        r##"# Lê um nome do campo "Entrada" e cumprimenta
nome = input().strip() or "visitante"
print(f"Olá, {nome}!")
"##,
        r##"# Função + laço: tabuada do 7
def tabuada(n):
    for i in range(1, 11):
        print(f"{n} x {i} = {n * i}")

tabuada(7)
"##,
    ]),
    ("powershell", [
        r##"# Mostra um texto na saída
Write-Output "Olá, mundo!"
"##,
        r##"# Lê um nome do campo "Entrada" e cumprimenta
$nome = [Console]::In.ReadLine()
if (-not $nome) { $nome = "visitante" }
Write-Output "Olá, $nome!"
"##,
        r##"# Função + laço: tabuada do 7
function Tabuada($n) {
  foreach ($i in 1..10) { Write-Output "$n x $i = $($n * $i)" }
}
Tabuada 7
"##,
    ]),
    ("c", [
        r##"#include <stdio.h>

// Mostra um texto na saída
int main(void) {
    printf("Olá, mundo!\n");
    return 0;
}
"##,
        r##"#include <stdio.h>

// Lê dois números do campo "Entrada" e soma
int main(void) {
    int a = 0, b = 0;
    if (scanf("%d %d", &a, &b) != 2) { printf("Digite dois números na Entrada\n"); return 1; }
    printf("%d + %d = %d\n", a, b, a + b);
    return 0;
}
"##,
        r##"#include <stdio.h>

// Função + laço: tabuada do 7
void tabuada(int n) {
    for (int i = 1; i <= 10; i++) printf("%d x %d = %d\n", n, i, n * i);
}

int main(void) {
    tabuada(7);
    return 0;
}
"##,
    ]),
    ("cpp", [
        r##"#include <iostream>

// Mostra um texto na saída
int main() {
    std::cout << "Olá, mundo!" << std::endl;
}
"##,
        r##"#include <iostream>
#include <string>

// Lê um nome do campo "Entrada" e cumprimenta
int main() {
    std::string nome;
    std::getline(std::cin, nome);
    if (nome.empty()) nome = "visitante";
    std::cout << "Olá, " << nome << "!" << std::endl;
}
"##,
        r##"#include <iostream>
#include <vector>

// Função + laço: soma de uma lista
int soma(const std::vector<int>& v) {
    int total = 0;
    for (int x : v) total += x;
    return total;
}

int main() {
    std::cout << "Soma: " << soma({3, 5, 8, 13}) << std::endl;
}
"##,
    ]),
    ("csharp", [
        r##"// Mostra um texto na saída (.NET 10: um arquivo .cs roda sozinho)
Console.WriteLine("Olá, mundo!");
"##,
        r##"// Lê um nome do campo "Entrada" e cumprimenta
var nome = Console.ReadLine();
if (string.IsNullOrWhiteSpace(nome)) nome = "visitante";
Console.WriteLine($"Olá, {nome}!");
"##,
        r##"// Função + laço: tabuada do 7
void Tabuada(int n)
{
    for (var i = 1; i <= 10; i++) Console.WriteLine($"{n} x {i} = {n * i}");
}

Tabuada(7);
"##,
    ]),
    ("java", [
        r##"// Mostra um texto na saída
public class Main {
    public static void main(String[] args) {
        System.out.println("Olá, mundo!");
    }
}
"##,
        r##"import java.util.Scanner;

// Lê um nome do campo "Entrada" e cumprimenta
public class Main {
    public static void main(String[] args) {
        Scanner in = new Scanner(System.in);
        String nome = in.hasNextLine() ? in.nextLine().trim() : "";
        System.out.println("Olá, " + (nome.isEmpty() ? "visitante" : nome) + "!");
    }
}
"##,
        r##"// Função + laço: tabuada do 7
public class Main {
    static void tabuada(int n) {
        for (int i = 1; i <= 10; i++) System.out.println(n + " x " + i + " = " + (n * i));
    }

    public static void main(String[] args) {
        tabuada(7);
    }
}
"##,
    ]),
    ("go", [
        r##"package main

import "fmt"

// Mostra um texto na saída
func main() {
	fmt.Println("Olá, mundo!")
}
"##,
        r##"package main

import (
	"bufio"
	"fmt"
	"os"
	"strings"
)

// Lê um nome do campo "Entrada" e cumprimenta
func main() {
	nome, _ := bufio.NewReader(os.Stdin).ReadString('\n')
	nome = strings.TrimSpace(nome)
	if nome == "" {
		nome = "visitante"
	}
	fmt.Printf("Olá, %s!\n", nome)
}
"##,
        r##"package main

import "fmt"

// Função + laço: tabuada do 7
func tabuada(n int) {
	for i := 1; i <= 10; i++ {
		fmt.Printf("%d x %d = %d\n", n, i, n*i)
	}
}

func main() {
	tabuada(7)
}
"##,
    ]),
    ("rust", [
        r##"// Mostra um texto na saída
fn main() {
    println!("Olá, mundo!");
}
"##,
        r##"use std::io::Read;

// Lê um nome do campo "Entrada" e cumprimenta
fn main() {
    let mut nome = String::new();
    std::io::stdin().read_to_string(&mut nome).unwrap();
    let nome = if nome.trim().is_empty() { "visitante" } else { nome.trim() };
    println!("Olá, {}!", nome);
}
"##,
        r##"// Função + laço: tabuada do 7
fn tabuada(n: i32) {
    for i in 1..=10 {
        println!("{} x {} = {}", n, i, n * i);
    }
}

fn main() {
    tabuada(7);
}
"##,
    ]),
    ("batch", [
        r##"@echo off
rem Mostra um texto na saída
echo Olá, mundo!
"##,
        r##"@echo off
rem Lê um nome do campo "Entrada" e cumprimenta
set /p NOME=
if "%NOME%"=="" set NOME=visitante
echo Olá, %NOME%!
"##,
        r##"@echo off
rem Laço: tabuada do 7
for /L %%i in (1,1,10) do (
  set /a R=7*%%i >nul
  call echo 7 x %%i = %%R%%
)
"##,
    ]),
];

/// Comments, texts and names of the examples, longest first where one is part of another.
const ENGLISH: [(&str, &str); 17] = [
    ("Mostra um texto na saída", "Prints a text to the output"),
    ("um arquivo .cs roda sozinho", "a .cs file runs on its own"),
    ("Lê um nome do campo \"Entrada\" e cumprimenta", "Reads a name from the \"Input\" field and says hello"),
    ("Lê dois números do campo \"Entrada\" e soma", "Reads two numbers from the \"Input\" field and adds them"),
    ("Digite dois números na Entrada", "Type two numbers in the Input field"),
    ("Função + laço: tabuada do 7", "Function + loop: the 7 times table"),
    ("Laço: tabuada do 7", "Loop: the 7 times table"),
    ("Função + laço: soma de uma lista", "Function + loop: sum of a list"),
    ("Olá, mundo!", "Hello, world!"),
    ("Olá, ", "Hello, "),
    ("visitante", "visitor"),
    ("Tabuada", "Table"),
    ("tabuada", "table"),
    ("Soma: ", "Sum: "),
    ("soma(", "sum("),
    ("nome", "name"),
    ("NOME", "NAME"),
];
pub fn text(lang: usize, n: usize, english: bool) -> String {
    let s = EXAMPLES[lang].1[n].to_string();
    if english { ENGLISH.iter().fold(s, |s, (pt, en)| s.replace(pt, en)) } else { s }
}
/// An example nobody changed.
pub fn untouched(lang: usize, s: &str) -> bool {
    (0..3).any(|n| [false, true].iter().any(|en| text(lang, n, *en) == s))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn english_examples_have_no_portuguese() {
        for (i, (lang, _)) in EXAMPLES.iter().enumerate() {
            for n in 0..3 {
                let s = text(i, n, true);
                assert!(s.is_ascii() && !["nome", "tabuada", "soma", "campo", "laço"].iter().any(|w| s.to_lowercase().contains(w)), "{lang}: {s}");
                assert!(untouched(i, &s) && !untouched(i, &format!("{s} ")));
            }
        }
    }
}

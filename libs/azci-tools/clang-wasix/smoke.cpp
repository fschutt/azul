// the smoke test of the row wasix-clang compiles and links this file: exceptions and std::println
#include <print>
#include <stdexcept>
#include <vector>
int main() {
  try { throw std::runtime_error("boom"); } catch (const std::exception& e) { std::println("throw {} {}", e.what(), 6 * 7); }
  std::vector<int> v{1, 2, 3};
  try { (void)v.at(7); } catch (const std::out_of_range&) { std::println("at out_of_range ok"); }
}

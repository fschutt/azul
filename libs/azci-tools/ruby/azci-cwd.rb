# A program of wasm32-unknown-wasip1 starts in "/" and the shell tells its folder in PWD: this file moves the program there.
pwd = ENV["PWD"]
if pwd && pwd.start_with?("/")
  begin
    Dir.chdir(pwd)
  rescue SystemCallError
    nil
  end
end

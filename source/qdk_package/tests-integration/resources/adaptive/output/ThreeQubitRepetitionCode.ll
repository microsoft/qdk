@0 = internal constant [4 x i8] c"0_t\00"
@1 = internal constant [6 x i8] c"1_t0b\00"
@2 = internal constant [6 x i8] c"2_t1i\00"
@array0 = internal constant [3 x ptr] [ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 2 to ptr)]
@array1 = internal constant [2 x ptr] [ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 2 to ptr)]

define i64 @ENTRYPOINT__main() #0 {
block_0:
  %var_4 = alloca i64
  %var_9 = alloca i64
  %var_13 = alloca i1
  %var_14 = alloca i64
  %var_18 = alloca i1
  %var_20 = alloca i64
  %var_34 = alloca i1
  %var_51 = alloca i1
  %var_52 = alloca i64
  call void @__quantum__rt__initialize(ptr null)
  call void @H(ptr inttoptr (i64 0 to ptr))
  call void @Z(ptr inttoptr (i64 0 to ptr))
  store i64 0, ptr %var_4
  call void @CNOT(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @CNOT(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 2 to ptr))
  store i64 1, ptr %var_9
  br label %block_1
block_1:
  %var_10 = load i64, ptr %var_9
  %var_11 = icmp sle i64 %var_10, 5
  store i1 true, ptr %var_13
  br i1 %var_11, label %block_2, label %block_3
block_2:
  %var_65 = load i1, ptr %var_13
  br i1 %var_65, label %block_4, label %block_5
block_3:
  store i1 false, ptr %var_13
  br label %block_2
block_4:
  store i64 1, ptr %var_14
  br label %block_6
block_5:
  call void @CNOT__Adj(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 2 to ptr))
  call void @CNOT__Adj(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 1 to ptr))
  call void @H(ptr inttoptr (i64 0 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 2 to ptr))
  %var_49 = call zeroext i1 @__quantum__rt__read_result(ptr inttoptr (i64 2 to ptr))
  store i1 %var_49, ptr %var_51
  store i64 0, ptr %var_52
  br label %block_7
block_6:
  %var_15 = load i64, ptr %var_14
  %var_16 = icmp sle i64 %var_15, 4
  store i1 true, ptr %var_18
  br i1 %var_16, label %block_8, label %block_9
block_7:
  %var_53 = load i64, ptr %var_52
  %var_54 = icmp slt i64 %var_53, 2
  br i1 %var_54, label %block_10, label %block_11
block_8:
  %var_74 = load i1, ptr %var_18
  br i1 %var_74, label %block_12, label %block_13
block_9:
  store i1 false, ptr %var_18
  br label %block_8
block_10:
  %var_68 = load i64, ptr %var_52
  %var_69_offset_chk = icmp slt i64 %var_68, 0
  %var_69_offset = select i1 %var_69_offset_chk, i64 1, i64 0
  %var_69 = getelementptr [2 x ptr], ptr @array1, i64 %var_69_offset, i64 %var_68
  %var_55 = load ptr, ptr %var_69
  call void @Reset(ptr %var_55)
  %var_58 = add i64 %var_68, 1
  store i64 %var_58, ptr %var_52
  br label %block_7
block_11:
  %var_59 = load i1, ptr %var_51
  %var_60 = load i64, ptr %var_4
  call void @__quantum__rt__tuple_record_output(i64 2, ptr @0)
  call void @__quantum__rt__bool_record_output(i1 zeroext %var_59, ptr @1)
  call void @__quantum__rt__int_record_output(i64 %var_60, ptr @2)
  ret i64 0
block_12:
  store i64 0, ptr %var_20
  br label %block_14
block_13:
  call void @CNOT(ptr inttoptr (i64 0 to ptr), ptr inttoptr (i64 3 to ptr))
  call void @CNOT(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 3 to ptr))
  call void @CNOT(ptr inttoptr (i64 1 to ptr), ptr inttoptr (i64 4 to ptr))
  call void @CNOT(ptr inttoptr (i64 2 to ptr), ptr inttoptr (i64 4 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 3 to ptr), ptr inttoptr (i64 0 to ptr))
  call void @__quantum__qis__mresetz__body(ptr inttoptr (i64 4 to ptr), ptr inttoptr (i64 1 to ptr))
  store i1 true, ptr %var_34
  %var_35 = call zeroext i1 @__quantum__rt__read_result(ptr inttoptr (i64 0 to ptr))
  br i1 %var_35, label %block_15, label %block_16
block_14:
  %var_21 = load i64, ptr %var_20
  %var_22 = icmp slt i64 %var_21, 3
  br i1 %var_22, label %block_17, label %block_18
block_15:
  %var_37 = call zeroext i1 @__quantum__rt__read_result(ptr inttoptr (i64 1 to ptr))
  br i1 %var_37, label %block_19, label %block_20
block_16:
  %var_40 = call zeroext i1 @__quantum__rt__read_result(ptr inttoptr (i64 1 to ptr))
  br i1 %var_40, label %block_21, label %block_22
block_17:
  %var_84 = load i64, ptr %var_20
  %var_85_offset_chk = icmp slt i64 %var_84, 0
  %var_85_offset = select i1 %var_85_offset_chk, i64 1, i64 0
  %var_85 = getelementptr [3 x ptr], ptr @array0, i64 %var_85_offset, i64 %var_84
  %var_23 = load ptr, ptr %var_85
  call void @Rx(double 1.5707963267948966, ptr %var_23)
  %var_30 = add i64 %var_84, 1
  store i64 %var_30, ptr %var_20
  br label %block_14
block_18:
  %var_82 = load i64, ptr %var_14
  %var_31 = add i64 %var_82, 1
  store i64 %var_31, ptr %var_14
  br label %block_6
block_19:
  call void @X(ptr inttoptr (i64 1 to ptr))
  br label %block_23
block_20:
  call void @X(ptr inttoptr (i64 0 to ptr))
  br label %block_23
block_21:
  call void @X(ptr inttoptr (i64 2 to ptr))
  br label %block_24
block_22:
  store i1 false, ptr %var_34
  br label %block_24
block_23:
  br label %block_25
block_24:
  br label %block_25
block_25:
  %var_42 = load i1, ptr %var_34
  br i1 %var_42, label %block_26, label %block_27
block_26:
  %var_79 = load i64, ptr %var_4
  %var_43 = add i64 %var_79, 1
  store i64 %var_43, ptr %var_4
  br label %block_27
block_27:
  %var_77 = load i64, ptr %var_9
  %var_44 = add i64 %var_77, 1
  store i64 %var_44, ptr %var_9
  br label %block_1
}

declare void @__quantum__rt__initialize(ptr)

define internal void @H(ptr %var_2) {
block_28:
  call void @__quantum__qis__h__body(ptr %var_2)
  ret void
}

declare void @__quantum__qis__h__body(ptr)

define internal void @Z(ptr %var_3) {
block_29:
  call void @__quantum__qis__z__body(ptr %var_3)
  ret void
}

declare void @__quantum__qis__z__body(ptr)

define internal void @CNOT(ptr %var_5, ptr %var_6) {
block_30:
  call void @__quantum__qis__cx__body(ptr %var_5, ptr %var_6)
  ret void
}

declare void @__quantum__qis__cx__body(ptr, ptr)

define internal void @Rx(double %var_26, ptr %var_27) {
block_31:
  call void @__quantum__qis__rx__body(double %var_26, ptr %var_27)
  ret void
}

declare void @__quantum__qis__rx__body(double, ptr)

declare void @__quantum__qis__mresetz__body(ptr, ptr) #1

declare zeroext i1 @__quantum__rt__read_result(ptr) #2

define internal void @X(ptr %var_39) {
block_32:
  call void @__quantum__qis__x__body(ptr %var_39)
  ret void
}

declare void @__quantum__qis__x__body(ptr)

define internal void @CNOT__Adj(ptr %var_45, ptr %var_46) {
block_33:
  call void @__quantum__qis__cx__body(ptr %var_45, ptr %var_46)
  ret void
}

define internal void @Reset(ptr %var_57) {
block_34:
  call void @__quantum__qis__reset__body(ptr %var_57)
  ret void
}

declare void @__quantum__qis__reset__body(ptr) #1

declare void @__quantum__rt__tuple_record_output(i64, ptr)

declare void @__quantum__rt__bool_record_output(i1 zeroext, ptr)

declare void @__quantum__rt__int_record_output(i64, ptr)

attributes #0 = { "entry_point" "output_labeling_schema" "qir_profiles"="adaptive_profile" "required_num_qubits"="5" "required_num_results"="3" }
attributes #1 = { "irreversible" }
attributes #2 = { nofree nosync nounwind willreturn memory(argmem: read) }

; module flags

!llvm.module.flags = !{!0, !1, !2, !3, !4, !5, !6, !7, !8, !9}

!0 = !{i32 1, !"qir_major_version", i32 2}
!1 = !{i32 7, !"qir_minor_version", i32 1}
!2 = !{i32 1, !"dynamic_qubit_management", i1 false}
!3 = !{i32 1, !"dynamic_result_management", i1 false}
!4 = !{i32 5, !"int_computations", !{!"i64"}}
!5 = !{i32 5, !"float_computations", !{!"double"}}
!6 = !{i32 7, !"backwards_branching", i2 3}
!7 = !{i32 1, !"arrays", i1 true}
!8 = !{i32 1, !"ir_functions", i1 true}
!9 = !{i32 1, !"writable_results", i1 true}
